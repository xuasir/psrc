//! 真实 AV 运行向量及失败状态契约见 docs/protocol/example-conformance.md。
use psengine_crypto::{MediaCipher, MediaDirection};
use psengine_takion::{security::PacketSecurity, wire::AvHeader, TakionVersion};
use serde_json::Value;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("vectors/real-av-example.json")).unwrap()
}
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn security(v: &Value) -> PacketSecurity {
    let key = hex(v["handshake"].as_str().unwrap()).try_into().unwrap();
    let secret = hex(v["secret"].as_str().unwrap()).try_into().unwrap();
    let mut security = PacketSecurity::default();
    security
        .install(
            MediaCipher::new(MediaDirection::ClientToHost, &key, &secret),
            MediaCipher::new(MediaDirection::HostToClient, &key, &secret),
        )
        .unwrap();
    security
}
fn header_matches(h: &AvHeader, o: &Value, name: &Value) {
    assert_eq!(h.video, o["video"].as_bool().unwrap(), "{name}");
    assert_eq!(h.metadata, o["metadata"].as_bool().unwrap(), "{name}");
    assert_eq!(
        h.nalu_metadata,
        o["nalu_metadata"]
            .as_str()
            .map(|s| hex(s).try_into().unwrap()),
        "{name}"
    );
    for (actual, field) in [
        (h.packet_index as u64, "packet_index"),
        (h.frame_index as u64, "frame_index"),
        (h.unit as u64, "unit"),
        (h.total as u64, "total"),
        (h.fec as u64, "fec"),
        (h.codec as u64, "codec"),
        (h.key_low as u64, "position"),
        (h.video_word as u64, "video_word"),
        (h.adaptive_index as u64, "adaptive_index"),
        (h.payload_offset as u64, "offset"),
    ] {
        assert_eq!(actual, o[field].as_u64().unwrap(), "{name}: {field}");
    }
    assert_eq!(h.haptics, o["haptics"].as_bool().unwrap(), "{name}");
    assert_eq!(
        (h.audio_unit_size, h.audio_source_count, h.audio_fec_count),
        (0, 0, 0),
        "{name}"
    );
}

#[test]
fn example_real_video_headers_gmac_plaintext_and_reverse_order() {
    let v = fixtures();
    let rows = v["cases"].as_array().unwrap();
    assert_eq!(rows.len(), 24);
    let mut security = security(&v);
    for row in rows.iter().chain(rows.iter().rev()) {
        let packet = hex(row["packet"].as_str().unwrap());
        let h = AvHeader::parse(TakionVersion::Ps4, &packet).unwrap();
        let o = &row["observed"];
        header_matches(&h, o, &row["name"]);
        assert_eq!(
            packet.len() - h.payload_offset,
            o["size"].as_u64().unwrap() as usize
        );
        assert!(o["captured_tag_valid"].as_bool().unwrap());
        assert_eq!(&packet[10..14], hex(o["gmac"].as_str().unwrap()));
        let before = security.receive_position();
        let opened = security
            .open(&packet, Some(h.payload_offset..packet.len()))
            .unwrap();
        assert_eq!(opened.position, o["position"].as_u64().unwrap());
        assert_eq!(
            &opened.bytes[..h.payload_offset],
            &packet[..h.payload_offset]
        );
        assert_eq!(
            &opened.bytes[h.payload_offset..],
            hex(o["plain"].as_str().unwrap())
        );
        assert_eq!(security.receive_position(), before);
        security.commit(&opened);
        assert_eq!(security.receive_position(), before.max(opened.position));
    }
}

#[test]
fn example_real_video_truncation_and_every_byte_tamper_preserve_watermark() {
    let v = fixtures();
    let mut security = security(&v);
    for row in v["cases"].as_array().unwrap() {
        let packet = hex(row["packet"].as_str().unwrap());
        let h = AvHeader::parse(TakionVersion::Ps4, &packet).unwrap();
        let before = security.receive_position();
        for length in 0..packet.len() {
            let cut = &packet[..length];
            // 长度可包含完整 AV 头，完整包认证仍需识别正文截断。
            let parsed = AvHeader::parse(TakionVersion::Ps4, cut);
            if length < 25.max(h.payload_offset) {
                assert!(parsed.is_err(), "{}: header length {length}", row["name"]);
            }
            assert!(
                security.open(cut, None).is_err(),
                "{}: truncation {length}",
                row["name"]
            );
            assert_eq!(security.receive_position(), before);
        }
        for index in 0..packet.len() {
            let mut damaged = packet.clone();
            damaged[index] ^= 1;
            assert!(
                security
                    .open(&damaged, Some(h.payload_offset..damaged.len()))
                    .is_err(),
                "{}: tamper {index}",
                row["name"]
            );
            assert_eq!(security.receive_position(), before);
        }
        assert!(security
            .open(&packet, Some(h.payload_offset..packet.len() + 1))
            .is_err());
        assert_eq!(security.receive_position(), before);
        let good = security
            .open(&packet, Some(h.payload_offset..packet.len()))
            .unwrap();
        security.commit(&good);
    }
}
