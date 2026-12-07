//! 有界操作序列复用正式VideoReceiver，交付集合独立核对全部网络参考。
use super::long_fixture::*;
use psengine_stream::{
    video::{VideoFragment, VideoLimits, VideoReceiver},
    Codec, StreamEvent, VideoConfig,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};
fn config() -> Vec<VideoConfig> {
    vec![VideoConfig {
        profile: 0,
        codec: Codec::Hevc,
        width: 128,
        height: 128,
        header: long_header(&[(0, true)], 1, false),
    }]
}
pub(super) fn exercise(data: &[u8]) {
    let mut receiver = VideoReceiver::new(VideoLimits::default(), config()).unwrap();
    let mut delivered = BTreeSet::<u16>::new();
    let now = Instant::now();
    for (step, row) in data.chunks(8).take(64).enumerate() {
        if row.len() < 4 {
            break;
        }
        let frame = 65500u16.wrapping_add(step as u16);
        let at = now + Duration::from_millis(step as u64 * 20);
        let bytes = match row[0] % 5 {
            0 => long_slice((row[1] % 16) as u32, 2, &[], 1, &[], &[], None),
            1 => long_slice(
                (row[1] % 16) as u32,
                1,
                &[],
                1,
                &[LongTerm {
                    value: 0,
                    used: true,
                    cycles: if row[2] & 1 == 0 {
                        Some(row[3] as u32)
                    } else {
                        None
                    },
                }],
                &[],
                None,
            ),
            2 => long_slice(
                (row[1] % 16) as u32,
                1,
                &[((row[2] % 32) as u32, true), ((row[3] % 16) as u32, false)],
                1,
                &[],
                &[],
                None,
            ),
            3 => {
                let rejected = frame.wrapping_sub((row[2] % 16) as u16);
                let _ = receiver.decoder_rejected(rejected, at);
                delivered.retain(|&old| (old.wrapping_sub(rejected) as i16) < 0);
                continue;
            }
            _ => {
                receiver.configure(config()).unwrap();
                delivered.clear();
                continue;
            }
        };
        let mut data = vec![0, 0];
        data.extend(bytes);
        let mut events = receiver
            .push(
                VideoFragment {
                    frame,
                    unit: 0,
                    total: 1,
                    fec: 0,
                    profile: 0,
                    codec: Codec::Hevc,
                    wire_codec: 0,
                    data,
                },
                at,
            )
            .unwrap();
        events.extend(receiver.tick(at + Duration::from_millis(20)));
        for event in events {
            if let StreamEvent::Video(unit) = event {
                if unit.independent {
                    delivered.clear();
                }
                let unique: BTreeSet<_> = unit.references.iter().copied().collect();
                assert_eq!(unique.len(), unit.references.len());
                assert!(unit.references.iter().all(|r| delivered.contains(r)));
                assert_eq!(unit.reference, unit.references.first().copied());
                assert!(delivered.insert(unit.frame));
                assert!(unit.data.len() <= 4 * 1024 * 1024);
            }
        }
        assert!(receiver.buffered_bytes() <= 16 * 1024 * 1024);
    }
}
