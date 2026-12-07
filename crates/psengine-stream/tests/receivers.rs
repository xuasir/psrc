use psengine_stream::{
    audio::*,
    bitstream::{Bitstream, Dependency},
    fec,
    stats::*,
    video::*,
    *,
};
use std::time::{Duration, Instant};
fn config() -> VideoConfig {
    VideoConfig {
        profile: 0,
        codec: Codec::H264,
        width: 1920,
        height: 1080,
        header: vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96],
    }
}
fn fragment(frame: u16, unit: u16, data: Vec<u8>) -> VideoFragment {
    VideoFragment {
        frame,
        unit,
        total: 3,
        fec: 1,
        profile: 0,
        codec: Codec::H264,
        wire_codec: 1,
        data,
    }
}
fn sources() -> Vec<Vec<u8>> {
    vec![
        vec![0, 2, 0, 0, 1, 0x65, 0, 0],
        vec![0, 3, 0x12, 0x34, 0x56, 0, 0, 0],
    ]
}
fn receiver() -> VideoReceiver {
    VideoReceiver::new(VideoLimits::default(), vec![config()]).unwrap()
}
#[test]
fn padded_video_recovers_from_parity_and_wraps() {
    let now = Instant::now();
    let mut r = receiver();
    let s = sources();
    let p = fec::encode(&s, 1).unwrap();
    assert!(r
        .push(fragment(65535, 2, p[0].clone()), now)
        .unwrap()
        .is_empty());
    let out = r.push(fragment(65535, 0, s[0][..6].to_vec()), now).unwrap();
    let StreamEvent::Video(unit) = out.last().unwrap() else {
        panic!()
    };
    assert_eq!(unit.data, [0, 0, 1, 0x65, 0x12, 0x34, 0x56]);
    assert_eq!(unit.recovered, 1);
    assert!(unit.independent);
    assert_eq!(r.buffered_bytes(), 0);
    let mut f = fragment(0, 0, vec![0, 0, 0, 0, 1, 0x65]);
    f.total = 1;
    f.fec = 0;
    assert!(r
        .push(f, now)
        .unwrap()
        .iter()
        .any(|e| matches!(e,StreamEvent::Video(v)if v.frame==0)));
}
#[test]
fn out_of_order_frames_wait_once_then_request_idr() {
    let now = Instant::now();
    let mut r = receiver();
    let s = sources();
    r.push(fragment(10, 0, s[0][..6].to_vec()), now).unwrap();
    let mut f = fragment(12, 0, vec![0, 0, 0, 0, 1, 0x41]);
    f.total = 1;
    f.fec = 0;
    r.push(f, now + Duration::from_millis(5)).unwrap();
    r.push(
        fragment(10, 0, s[0][..6].to_vec()),
        now + Duration::from_millis(15),
    )
    .unwrap();
    let out = r.tick(now + Duration::from_millis(22));
    assert!(out.contains(&StreamEvent::VideoLost(LostRange { start: 10, end: 10 })));
    assert!(out.contains(&StreamEvent::VideoLost(LostRange { start: 11, end: 11 })));
    assert!(out.contains(&StreamEvent::RequestIdr));
    assert!(!out.iter().any(|e| matches!(e, StreamEvent::Video(_))));
    assert!(!r
        .tick(now + Duration::from_millis(23))
        .contains(&StreamEvent::RequestIdr));
}
#[test]
fn duplicate_conflict_and_budget_are_explicit() {
    let now = Instant::now();
    let mut r = receiver();
    let s = sources();
    r.push(fragment(1, 0, s[0][..6].to_vec()), now).unwrap();
    assert!(r
        .push(fragment(1, 0, s[0][..6].to_vec()), now)
        .unwrap()
        .is_empty());
    let mut bad = s[0][..6].to_vec();
    bad[2] = 8;
    assert_eq!(
        r.push(fragment(1, 0, bad), now).unwrap_err(),
        StreamError::Conflict
    );
    assert!(r
        .tick(now)
        .contains(&StreamEvent::VideoLost(LostRange { start: 1, end: 1 })));
    assert!(matches!(
        r.push(fragment(2, 0, vec![255; 65535]), now),
        Err(StreamError::Budget(_))
    ));
    let mut f = fragment(32770, 0, vec![0, 0]);
    f.total = 1;
    f.fec = 0;
    assert_eq!(r.push(f, now).unwrap_err(), StreamError::Ambiguous);
}
#[test]
fn fec_rejects_insufficient_and_budget_without_commit() {
    let s = sources();
    let p = fec::encode(&s, 1).unwrap();
    let mut shards = vec![None, None, Some(p[0].clone())];
    assert_eq!(
        fec::recover(&mut shards, 2, 1024).unwrap_err(),
        StreamError::Insufficient
    );
    shards[0] = Some(s[0].clone());
    let before = shards.clone();
    assert_eq!(
        fec::recover(&mut shards, 2, 1).unwrap_err(),
        StreamError::Budget("FEC 运算")
    );
    assert_eq!(before, shards);
}
fn packet(frame: u16, src: &[u8], copies: &[u8]) -> AudioPacket {
    AudioPacket {
        frame,
        source: src.len() as u8,
        redundant: copies.len() as u8,
        unit_size: 1,
        total: (src.len() + copies.len()) as u16,
        codec: 5,
        data: src.iter().chain(copies).copied().collect(),
    }
}
#[test]
fn audio_copies_restore_gaps_source_wins_and_duplicates_deliver_once() {
    let now = Instant::now();
    let mut r = AudioReceiver::new(
        AudioKind::Audio,
        AudioLimits {
            prefill: 4,
            ..Default::default()
        },
    )
    .unwrap();
    r.push(packet(2, &[2], &[0, 1]), now).unwrap();
    r.push(packet(1, &[99], &[]), now).unwrap();
    let out = r.tick(now + Duration::from_millis(20));
    let units: Vec<_> = out
        .into_iter()
        .filter_map(|e| {
            if let StreamEvent::Audio(a) = e {
                Some(a)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(units.iter().map(|a| a.frame).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(units[0].recovered);
    assert_eq!(units[1].data, [99]);
    assert!(!units[1].recovered);
    assert!(r
        .push(packet(2, &[2], &[0, 1]), now + Duration::from_millis(20))
        .unwrap()
        .is_empty());
}
#[test]
fn audio_prefill_and_gap_wait_are_fixed_and_haptics_are_independent() {
    let now = Instant::now();
    let mut r = AudioReceiver::new(AudioKind::Haptics, AudioLimits::default()).unwrap();
    assert!(r.push(packet(65535, &[1], &[]), now).unwrap().is_empty());
    let out = r.tick(now + Duration::from_millis(20));
    assert!(matches!(&out[0],StreamEvent::Audio(a)if a.kind==AudioKind::Haptics));
    r.push(packet(2, &[3], &[]), now + Duration::from_millis(21))
        .unwrap();
    assert!(r.tick(now + Duration::from_millis(40)).is_empty());
    let out = r.tick(now + Duration::from_millis(41));
    assert_eq!(
        out[0],
        StreamEvent::AudioLost {
            kind: AudioKind::Haptics,
            range: LostRange { start: 0, end: 1 }
        }
    );
    assert!(matches!(&out[1],StreamEvent::Audio(a)if a.frame==2));
}
#[test]
fn malformed_audio_and_initial_underflow_are_handled() {
    let now = Instant::now();
    let mut r = AudioReceiver::new(
        AudioKind::Audio,
        AudioLimits {
            prefill: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let out = r.push(packet(0, &[7], &[1, 2]), now).unwrap();
    assert!(matches!(&out[0],StreamEvent::Audio(a)if a.frame==0));
    let mut p = packet(1, &[1], &[]);
    p.total = 2;
    assert!(r.push(p, now).is_err());
}
#[test]
fn stats_dedupe_reorder_wrap_scale_and_cap() {
    let mut w = SequenceWindow::default();
    for seq in [65534, 0, 65535, 0, 2] {
        w.observe(seq).unwrap();
    }
    let a = w.finish();
    assert_eq!(
        a,
        NetworkStats {
            received: 4,
            lost: 1,
            recovered: 0
        }
    );
    w.observe(0).unwrap();
    assert_eq!(w.finish(), NetworkStats::default());
    let r = report(
        NetworkStats {
            received: 90000,
            lost: 10000,
            recovered: 2,
        },
        Some(0.05),
    );
    assert_eq!(r.actual.lost, 10000);
    assert_eq!(r.reported_received as u32 + r.reported_lost as u32, 65535);
    assert_eq!(r.reported_lost, 3276);
}
#[test]
fn truncated_sps_slice_and_three_byte_prefix_are_bounded() {
    let p = Bitstream::new(Codec::H264, &config().header);
    for n in 0..5 {
        assert_eq!(
            p.analyze(&[0, 0, 1, 0x41, 0][..n]).dependency,
            Dependency::Unknown
        );
    }
    assert_eq!(
        p.analyze(&[0, 0, 1, 0x65, 0]).dependency,
        Dependency::Independent
    );
    assert_eq!(
        Bitstream::new(Codec::Hevc, &[0, 0, 1, 0x42, 1]).frame_bits(),
        None
    );
}
#[test]
fn hevc_missing_reference_repairs_to_delivered_frame_and_profile_resets_chain() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("vectors/bitstream.json")).unwrap();
    let hex = |s: &str| {
        s.as_bytes()
            .chunks_exact(2)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
            .collect::<Vec<_>>()
    };
    let case = |name: &str| {
        vectors["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == name)
            .unwrap()["data"]
            .as_str()
            .unwrap()
    };
    let cfg = VideoConfig {
        codec: Codec::Hevc,
        header: hex(case("hevc-sps")),
        ..config()
    };
    let mut second = cfg.clone();
    second.profile = 1;
    let mut receiver = VideoReceiver::new(VideoLimits::default(), vec![cfg, second]).unwrap();
    let now = Instant::now();
    let packet = |frame, profile, name: &str| {
        let mut data = vec![0, 0];
        data.extend(hex(case(name)));
        VideoFragment {
            frame,
            unit: 0,
            total: 1,
            fec: 0,
            profile,
            codec: Codec::Hevc,
            wire_codec: 2,
            data,
        }
    };
    receiver.push(packet(10, 0, "hevc-idr"), now).unwrap();
    receiver.push(packet(11, 0, "hevc-p-100"), now).unwrap();
    receiver.push(packet(13, 0, "hevc-p-100"), now).unwrap();
    let out = receiver.tick(now + Duration::from_millis(16));
    assert!(out.contains(&StreamEvent::VideoLost(LostRange { start: 12, end: 12 })));
    assert!(out.iter().any(
        |e| matches!(e,StreamEvent::Video(v)if v.frame==13&&v.repaired&&v.reference==Some(11))
    ));
    let switched = receiver
        .push(packet(14, 1, "hevc-p-100"), now + Duration::from_millis(17))
        .unwrap();
    assert!(switched.contains(&StreamEvent::VideoLost(LostRange { start: 14, end: 14 })));
    assert!(switched
        .iter()
        .any(|e| matches!(e,StreamEvent::VideoConfig(c)if c.profile==1)));
    assert!(receiver
        .push(packet(15, 1, "hevc-idr"), now + Duration::from_millis(18))
        .unwrap()
        .iter()
        .any(|e| matches!(e,StreamEvent::Video(v)if v.independent)));
}
#[test]
fn decode_rejection_and_finite_idr_retries_wait_for_independent_frame() {
    let mut r = receiver();
    let now = Instant::now();
    let mut f = fragment(1, 0, vec![0, 0, 0, 0, 1, 0x65, 0x80]);
    f.total = 1;
    f.fec = 0;
    r.push(f, now).unwrap();
    assert!(r
        .decoder_rejected(1, now)
        .contains(&StreamEvent::RequestIdr));
    for i in 1..5 {
        assert!(r
            .tick(now + Duration::from_millis(i * 200))
            .contains(&StreamEvent::RequestIdr));
    }
    assert!(!r
        .tick(now + Duration::from_millis(1000))
        .contains(&StreamEvent::RequestIdr));
    let mut f = fragment(2, 0, vec![0, 0, 0, 0, 1, 0x65, 0x80]);
    f.total = 1;
    f.fec = 0;
    assert!(r
        .push(f, now + Duration::from_millis(1001))
        .unwrap()
        .iter()
        .any(|e| matches!(e,StreamEvent::Video(v)if v.independent)));
    assert!(r.tick(now + Duration::from_millis(1200)).is_empty());
}
#[test]
fn raw_codec_conflict_and_empty_frame_report_errors() {
    let now = Instant::now();
    let mut r = receiver();
    let s = sources();
    r.push(fragment(1, 0, s[0][..6].to_vec()), now).unwrap();
    let mut other = fragment(1, 1, s[1][..5].to_vec());
    other.wire_codec = 2;
    assert_eq!(r.push(other, now).unwrap_err(), StreamError::Conflict);
    r.tick(now);
    let mut empty = fragment(2, 0, vec![0, 0]);
    empty.total = 1;
    empty.fec = 0;
    let out = r.push(empty, now).unwrap();
    assert!(out.contains(&StreamEvent::Error(StreamError::Invalid("视频编码帧为空"))));
}
