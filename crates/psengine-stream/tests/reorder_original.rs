//! 原始重排工具到主动媒体交付的映射，依据 docs/protocol/example-conformance.md。
use psengine_stream::{audio::*, AudioKind, LostRange, StreamEvent};
use serde_json::Value;
use std::time::{Duration, Instant};

fn events() -> Vec<Value> {
    let v: Value =
        serde_json::from_str(include_str!("vectors/reorderqueue-original.json")).unwrap();
    v["events"].as_array().unwrap().clone()
}
fn packet(frame: u16, value: u8) -> AudioPacket {
    AudioPacket {
        frame,
        source: 1,
        redundant: 0,
        unit_size: 1,
        total: 1,
        codec: 5,
        data: vec![value],
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Output {
    Unit(u16, u8),
    Lost(u16, u16),
}
fn outputs(events: Vec<StreamEvent>, kind: AudioKind) -> Vec<Output> {
    events
        .into_iter()
        .map(|e| match e {
            StreamEvent::Audio(a) => {
                assert_eq!(a.kind, kind);
                assert_eq!(a.codec, 5);
                assert!(!a.recovered);
                assert_eq!(a.data.len(), 1);
                Output::Unit(a.frame, a.data[0])
            }
            StreamEvent::AudioLost {
                kind: actual,
                range: LostRange { start, end },
            } => {
                assert_eq!(actual, kind);
                Output::Lost(start, end)
            }
            e => panic!("unexpected {e:?}"),
        })
        .collect()
}

#[test]
fn original_all_23_reorder_operations_map_to_active_audio_delivery() {
    use Output::*;
    let rows = events();
    assert_eq!(rows.len(), 24);
    assert_eq!(rows[23]["assertions"], 167);
    let reference: Vec<_> = rows
        .iter()
        .filter(|r| r["kind"] == "pull" && r["ok"] == 1)
        .map(|r| {
            Unit(
                r["sequence"].as_u64().unwrap() as u16,
                r["value"].as_u64().unwrap() as u8,
            )
        })
        .collect();
    assert_eq!(
        reference,
        [
            Unit(42, 0),
            Unit(44, 3),
            Unit(45, 2),
            Unit(46, 1),
            Unit(47, 5),
            Unit(1337, 6),
            Unit(2000, 8)
        ]
    );
    let mut r = AudioReceiver::new(
        AudioKind::Audio,
        AudioLimits {
            units: 4,
            prefill: 1,
            wait: Duration::from_millis(20),
        },
    )
    .unwrap();
    let mut now = Instant::now();
    let mut all = Vec::new();
    let mut waiting_jump = false;
    for (i, row) in rows[..23].iter().enumerate() {
        let out = match row["kind"].as_str().unwrap() {
            "push" => {
                let frame = row["sequence"].as_u64().unwrap() as u16;
                waiting_jump = matches!(frame, 1337 | 2000);
                r.push(packet(frame, row["value"].as_u64().unwrap() as u8), now)
                    .unwrap()
            }
            "pull" => {
                if waiting_jump {
                    assert!(r.tick(now + Duration::from_millis(19)).is_empty());
                    now += Duration::from_millis(20);
                    waiting_jump = false;
                }
                r.tick(now)
            }
            k => panic!("unexpected {k}"),
        };
        let expected = match i {
            1 => vec![Unit(42, 0)],
            10 => vec![Unit(43, 4), Unit(44, 3), Unit(45, 2), Unit(46, 1)],
            11 => vec![Unit(47, 5)],
            19 => vec![Lost(48, 1336), Unit(1337, 6)],
            20 => vec![Unit(1338, 7)],
            22 => vec![Lost(1339, 1999), Unit(2000, 8)],
            _ => vec![],
        };
        let actual = outputs(out, AudioKind::Audio);
        assert_eq!(actual, expected, "operation {i}: {row}");
        all.extend(actual);
    }
    assert_eq!(
        all,
        [
            Unit(42, 0),
            Unit(43, 4),
            Unit(44, 3),
            Unit(45, 2),
            Unit(46, 1),
            Unit(47, 5),
            Lost(48, 1336),
            Unit(1337, 6),
            Unit(1338, 7),
            Lost(1339, 1999),
            Unit(2000, 8)
        ]
    );
    assert!(r.tick(now + Duration::from_secs(1)).is_empty());
}

#[test]
fn original_reorder_inputs_drive_capacity_and_wrap_in_both_audio_channels() {
    use Output::*;
    let rows = events();
    let source = |frame| {
        rows.iter()
            .find(|r| r["kind"] == "push" && r["sequence"] == frame)
            .unwrap()
    };
    for initial in [42u16, 65534] {
        let frame = |v: u16| initial.wrapping_add(v - 42);
        for kind in [AudioKind::Audio, AudioKind::Haptics] {
            let mut r = AudioReceiver::new(
                kind,
                AudioLimits {
                    units: 4,
                    prefill: 4,
                    wait: Duration::from_millis(20),
                },
            )
            .unwrap();
            let start = Instant::now();
            let value = |v| source(v)["value"].as_u64().unwrap() as u8;
            assert!(r
                .push(packet(frame(42), value(42)), start)
                .unwrap()
                .is_empty());
            assert!(r.tick(start + Duration::from_millis(19)).is_empty());
            let now = start + Duration::from_millis(20);
            assert_eq!(outputs(r.tick(now), kind), [Unit(frame(42), 0)]);
            for seq in [46, 45, 44, 47, 47] {
                assert!(r
                    .push(packet(frame(seq), value(seq.into())), now)
                    .unwrap()
                    .is_empty());
            }
            assert!(r.tick(now).is_empty());
            assert_eq!(
                outputs(r.push(packet(frame(48), 9), now).unwrap(), kind),
                [
                    Lost(frame(43), frame(43)),
                    Unit(frame(44), 3),
                    Unit(frame(45), 2),
                    Unit(frame(46), 1),
                    Unit(frame(47), 5),
                    Unit(frame(48), 9),
                ]
            );
            assert!(r
                .push(packet(frame(43), value(43)), now)
                .unwrap()
                .is_empty());
            assert!(r.tick(now + Duration::from_secs(1)).is_empty());
        }
    }
}
