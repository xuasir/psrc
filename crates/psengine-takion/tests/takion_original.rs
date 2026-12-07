//! 原始 AV/拥塞与发送窗口轨迹，契约见 docs/protocol/example-conformance.md。
use psengine_crypto::{MediaCipher, MediaDirection};
use psengine_takion::{reliable::*, security::PacketSecurity, wire::*, TakionError, TakionVersion};
use serde_json::Value;
use std::{cmp::Ordering, time::Duration};

fn events(name: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(include_str!("vectors/takion-original.json")).unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["test"] == name)
        .cloned()
        .collect()
}
fn number(v: &Value) -> u32 {
    v.as_u64().unwrap().try_into().unwrap()
}
fn sequences(v: &Value) -> Vec<u32> {
    v.as_array().unwrap().iter().map(number).collect()
}
fn hex(v: &Value) -> Vec<u8> {
    v.as_str()
        .unwrap()
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn original_av_single_packet_all_fields_and_payload() {
    let rows = events("takion/av_packet_parse");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["assertions"], 11);
    let row = &rows[0];
    let input = hex(&row["input"]);
    assert_eq!(input.len(), 174);
    assert_eq!(row["error"], 0);
    let h = AvHeader::parse(TakionVersion::Ps4, &input).unwrap();
    assert!(h.video);
    assert_eq!(h.packet_index as u32, number(&row["packet_index"]));
    assert_eq!(h.frame_index as u32, number(&row["frame_index"]));
    assert_eq!(h.unit as u32, number(&row["unit"]));
    assert_eq!(h.total as u32, number(&row["total"]));
    assert_eq!(h.fec as u32, number(&row["fec"]));
    assert_eq!(h.codec as u32, number(&row["codec"]));
    assert_eq!(h.video_word as u32, number(&row["word"]));
    assert_eq!(h.adaptive_index as u32, number(&row["adaptive"]));
    assert_eq!(u32::from(h.metadata), number(&row["metadata"]));
    assert_eq!(h.nalu_metadata, None);
    assert_eq!(h.key_low, number(&row["position"]));
    assert_eq!(h.payload_offset, number(&row["offset"]) as usize);
    assert_eq!(
        input[h.payload_offset..].len(),
        number(&row["size"]) as usize
    );
}

#[test]
fn original_congestion_encoding_and_gmac() {
    let rows = events("takion/format_congestion");
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[3]["assertions"], 2);
    let material = &rows[0];
    assert_eq!(material["index"], 2);
    let handshake = hex(&material["handshake"]).try_into().unwrap();
    let shared = hex(&material["shared"]).try_into().unwrap();
    let mut security = PacketSecurity::default();
    security
        .install(
            MediaCipher::new(MediaDirection::ClientToHost, &handshake, &shared),
            MediaCipher::new(MediaDirection::HostToClient, &handshake, &shared),
        )
        .unwrap();
    let expected = hex(&rows[1]["output"]);
    let packet = Congestion::parse(&expected).unwrap();
    assert_eq!(
        packet,
        Congestion {
            word: 0x42,
            received: 26,
            lost: 10
        }
    );
    let position = rows[1]["position"].as_u64().unwrap();
    let mut encoded = packet.encode(position);
    assert_eq!(encoded, expected);
    assert_eq!(rows[2]["position"], rows[1]["position"]);
    assert_eq!(rows[2]["error"], 0);
    security.seal(&mut encoded, position, None).unwrap();
    assert_eq!(encoded, hex(&rows[2]["output"]));
}

#[test]
fn original_random_send_buffer_all_ack_removal_relations() {
    let rows = events("takion/send_buffer");
    assert_eq!(rows.len(), 59);
    assert_eq!(rows.last().unwrap()["assertions"], 59);
    let pushes: Vec<_> = rows.iter().filter(|r| r["kind"] == "push").collect();
    assert_eq!(pushes.len(), 49);
    let initial: Vec<_> = pushes[..48]
        .iter()
        .map(|r| number(&r["sequence"]))
        .collect();
    assert!(pushes[..48].iter().all(|r| r["error"] == 0));
    assert_eq!(pushes[48]["error"], 5);
    assert_eq!(pushes[48]["before"], pushes[48]["after"]);
    let acks: Vec<_> = rows.iter().filter(|r| r["kind"] == "ack").collect();
    assert_eq!(acks.len(), 9);
    assert_eq!(sequences(&acks[0]["before"]), initial);
    for (i, row) in acks.iter().enumerate() {
        assert_eq!(row["error"], 0);
        let ack = number(&row["sequence"]);
        // 原始任意序号轨迹验证线上 ACK 比较关系；连续分配由下面的正式发送器验证。
        let kept: Vec<_> = sequences(&row["before"])
            .into_iter()
            .filter(|s| sequence_order(*s, ack).unwrap() == Ordering::Greater)
            .collect();
        assert_eq!(kept, sequences(&row["after"]), "ACK {i}");
        if let Some(next) = acks.get(i + 1) {
            assert_eq!(row["after"], next["before"]);
        }
    }
    assert!(sequences(&acks.last().unwrap()["after"]).is_empty());
}

fn bounded_trace(name: &str) {
    let rows = events(name);
    assert_eq!(rows.len(), 53);
    let initial = number(&rows[0]["sequence"]);
    let window = 65536;
    let mut sender = ReliableSender::new(
        initial,
        window,
        ReliabilityConfig {
            pending_limit: 48,
            queued_packet_limit: 48,
            ..Default::default()
        },
    )
    .unwrap();
    let mut sent = 0;
    for row in rows.iter().filter(|r| r["kind"] == "push") {
        let seq = number(&row["sequence"]);
        assert_eq!(sender.pending_count(), number(&row["before"]) as usize);
        let result = sender.enqueue(1, 0, &[5], 100);
        if row["error"] == 0 {
            assert_eq!(result.unwrap(), (seq, seq));
            sender
                .transmit(
                    Duration::ZERO,
                    |f, _| control_packet(4, 0, Chunk::Data, u8::from(f.last), &f.encode()),
                    |_| {
                        sent += 1;
                        Ok(())
                    },
                )
                .unwrap();
            assert!(sender.is_pending(seq));
        } else {
            assert!(matches!(result, Err(TakionError::Backpressure)));
            assert!(!sender.is_pending(seq));
        }
        assert_eq!(sender.pending_count(), number(&row["after"]) as usize);
        assert_eq!(sender.queued_count(), 0);
    }
    assert_eq!(sent, 48);
    let ack = |seq| DataAck {
        cumulative: seq,
        window,
        gaps: vec![],
        duplicates: vec![],
    };
    assert!(matches!(
        sender.acknowledge(&ack(initial.wrapping_add(48))),
        Err(TakionError::FutureAck)
    ));
    assert_eq!(sender.pending_count(), 48);
    for row in rows.iter().filter(|r| r["kind"] == "ack") {
        let before = sequences(&row["before"]);
        let after = sequences(&row["after"]);
        assert_eq!(row["error"], 0);
        assert_eq!(sender.pending_count(), before.len());
        assert!(before.iter().all(|s| sender.is_pending(*s)));
        let removed = sender.acknowledge(&ack(number(&row["sequence"]))).unwrap();
        assert_eq!(
            removed,
            before
                .into_iter()
                .filter(|s| !after.contains(s))
                .collect::<Vec<_>>()
        );
        assert_eq!(sender.pending_count(), after.len());
        for i in 0..48 {
            let s = initial.wrapping_add(i);
            assert_eq!(sender.is_pending(s), after.contains(&s));
        }
    }
    assert!(sender.idle());
}
#[test]
fn original_bounded_sender_normal_sequence_trace() {
    bounded_trace("bounded/0");
}
#[test]
fn original_bounded_sender_wrap_sequence_trace() {
    bounded_trace("bounded/1");
}
