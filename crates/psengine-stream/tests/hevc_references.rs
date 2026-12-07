#[path = "support/hevc.rs"]
mod hevc;
use hevc::*;
use psengine_stream::{
    video::{VideoFragment, VideoLimits, VideoReceiver},
    Codec, StreamEvent, VideoConfig,
};
use std::time::{Duration, Instant};
fn receiver(active: u32) -> VideoReceiver {
    VideoReceiver::new(
        VideoLimits::default(),
        vec![VideoConfig {
            profile: 0,
            codec: Codec::Hevc,
            width: 128,
            height: 128,
            header: header(active, &[]),
        }],
    )
    .unwrap()
}
fn push(
    receiver: &mut VideoReceiver,
    frame: u16,
    poc: u32,
    kind: u32,
    refs: &[(u32, bool)],
    now: Instant,
) -> Vec<StreamEvent> {
    push_bytes(receiver, frame, slice(0, poc, true, kind, refs, false), now)
}
fn push_bytes(
    receiver: &mut VideoReceiver,
    frame: u16,
    bytes: Vec<u8>,
    now: Instant,
) -> Vec<StreamEvent> {
    let mut data = vec![0, 0];
    data.extend(bytes);
    receiver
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
            now,
        )
        .unwrap()
}
#[test]
fn poc_and_frame_sequence_wrap_independently_and_map_actual_history() {
    let mut r = receiver(1);
    let now = Instant::now();
    assert!(push(&mut r, 65534, 14, 2, &[], now)
        .iter()
        .any(|v| matches!(v, StreamEvent::Video(_))));
    for (frame, poc, delta, expected) in [(65535, 15, 0, 65534), (0, 0, 0, 65535), (1, 2, 1, 0)] {
        let events = push(&mut r, frame, poc, 1, &[(delta, true)], now);
        assert!(
            events
                .iter()
                .any(|v| matches!(v,StreamEvent::Video(unit) if unit.reference==Some(expected))),
            "{events:?}"
        );
    }
}
#[test]
fn active_multiple_references_use_the_first_real_picture_and_all_must_exist() {
    let mut r = receiver(2);
    let now = Instant::now();
    push(&mut r, 100, 0, 2, &[], now);
    push(&mut r, 101, 1, 1, &[(0, true)], now);
    let events = push(&mut r, 102, 3, 1, &[(1, true), (0, true)], now);
    assert!(
        events
            .iter()
            .any(|v| matches!(v,StreamEvent::Video(unit) if unit.reference==Some(101))),
        "{events:?}"
    );
    assert!(events
        .iter()
        .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[101,100])));
    let mut r = receiver(2);
    push(&mut r, 100, 0, 2, &[], now);
    push(&mut r, 102, 2, 1, &[(1, true), (0, true)], now);
    let events = r.tick(now + Duration::from_millis(20));
    assert!(
        events.iter().all(|v| !matches!(v, StreamEvent::Video(_))),
        "{events:?}"
    );
    assert!(events
        .iter()
        .any(|v| matches!(v,StreamEvent::VideoLost(range) if range.start==102)));
}

#[test]
fn b_picture_can_reference_a_future_poc_already_delivered_in_decode_order() {
    let now = Instant::now();
    let mut r = receiver(1);
    r.configure(vec![VideoConfig {
        profile: 0,
        codec: Codec::Hevc,
        width: 128,
        height: 128,
        header: predicted_header(),
    }])
    .unwrap();
    let initial = push_bytes(&mut r, 100, intra_sps_slice(6, 0, 2), now);
    assert!(initial
        .iter()
        .any(|v| matches!(v,StreamEvent::Video(unit) if unit.independent)));
    let mut data = vec![0, 0];
    data.extend(explicit_with_sets(8, &[(1, true)]));
    let events = r
        .push(
            VideoFragment {
                frame: 101,
                unit: 0,
                total: 1,
                fec: 0,
                profile: 0,
                codec: Codec::Hevc,
                wire_codec: 0,
                data,
            },
            now,
        )
        .unwrap();
    assert!(
        events.iter().any(|v| matches!(v, StreamEvent::Video(_))),
        "{events:?}"
    );
    let mut data = vec![0, 0];
    data.extend(predicted_b_slice(7));
    let events = r
        .push(
            VideoFragment {
                frame: 102,
                unit: 0,
                total: 1,
                fec: 0,
                profile: 0,
                codec: Codec::Hevc,
                wire_codec: 0,
                data,
            },
            now,
        )
        .unwrap();
    assert!(
        events
            .iter()
            .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[100,101])),
        "{events:?}"
    );
}

#[test]
fn a_long_delta_cannot_alias_a_recent_picture_with_matching_low_poc() {
    let mut r = receiver(1);
    let now = Instant::now();
    push(&mut r, 100, 0, 2, &[], now);
    let events = push(&mut r, 101, 1, 1, &[(16, true)], now);
    assert!(
        events.iter().all(|v| !matches!(v, StreamEvent::Video(_))),
        "{events:?}"
    );
    assert!(events.iter().any(|v| matches!(v, StreamEvent::RequestIdr)));
}
