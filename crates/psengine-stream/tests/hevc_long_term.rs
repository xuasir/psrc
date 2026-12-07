#[path = "support/hevc.rs"]
mod hevc;
#[path = "support/hevc_long_term.rs"]
mod long;
use long::*;
use psengine_stream::{
    bitstream::{Bitstream, Dependency, PictureReference},
    video::{VideoFragment, VideoLimits, VideoReceiver},
    Codec, StreamError, StreamEvent, VideoConfig,
};
use std::time::Instant;
fn parser(entries: &[(u32, bool)], active: u32, lists: bool) -> Bitstream {
    Bitstream::new(Codec::Hevc, &long_header(entries, active, lists))
}
fn lt(value: u32, cycles: Option<u32>) -> LongTerm {
    LongTerm {
        value,
        used: true,
        cycles,
    }
}
fn receiver() -> VideoReceiver {
    VideoReceiver::new(
        VideoLimits::default(),
        vec![VideoConfig {
            profile: 0,
            codec: Codec::Hevc,
            width: 128,
            height: 128,
            header: long_header(&[(0, true)], 1, false),
        }],
    )
    .unwrap()
}
fn push(r: &mut VideoReceiver, frame: u16, bytes: Vec<u8>) -> Vec<StreamEvent> {
    let mut data = vec![0, 0];
    data.extend(bytes);
    r.push(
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
        Instant::now(),
    )
    .unwrap()
}
#[test]
fn sps_and_explicit_long_term_references_are_known_without_short_term_entries() {
    for (entries, sps, explicit) in [
        (vec![(0, true)], vec![lt(0, Some(1))], vec![]),
        (vec![], vec![], vec![lt(0, None)]),
    ] {
        let a = parser(&entries, 1, false).analyze(&long_slice(
            2,
            1,
            &[],
            entries.len(),
            &sps,
            &explicit,
            None,
        ));
        assert_eq!(a.dependency, Dependency::PictureOrder);
        assert_eq!(a.picture_order().unwrap().lsb, 2);
    }
}
#[test]
fn a_long_term_flag_with_zero_entries_still_parses_short_term_and_mixed_lists() {
    let a = parser(&[], 1, false).analyze(&long_slice(3, 1, &[(0, true)], 0, &[], &[], None));
    assert_eq!(a.dependency, Dependency::Previous(1));
    let a = parser(&[(0, true)], 2, true).analyze(&long_slice(
        3,
        1,
        &[(0, true)],
        1,
        &[lt(0, Some(0))],
        &[],
        Some(&[1, 0]),
    ));
    assert_eq!(a.dependency, Dependency::PictureOrder);
    assert_eq!(a.reference_deltas(), &[-1]);
}
#[test]
fn range_extensions_preserve_reference_semantics_and_bound_chroma_lists() {
    let mut header = sps_long(&[], true);
    header.extend(range_pps(true, 6, 0));
    assert_eq!(
        Bitstream::new(Codec::Hevc, &header)
            .analyze(&long_slice(3, 1, &[(0, true)], 0, &[], &[], None))
            .dependency,
        Dependency::Previous(1)
    );
    for bad in [range_pps(false, 7, 0), range_pps(false, 1, 1)] {
        let mut header = sps_long(&[], true);
        header.extend(bad);
        assert_eq!(
            Bitstream::new(Codec::Hevc, &header)
                .analyze(&long_slice(3, 1, &[(0, true)], 0, &[], &[], None))
                .dependency,
            Dependency::Unknown
        );
    }
}
#[test]
fn long_term_history_survives_twenty_frames_and_multiple_poc_cycles() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    for poc in 1..=34 {
        let events = push(
            &mut r,
            100 + poc as u16,
            long_slice(poc % 16, 1, &[], 1, &[lt(0, Some(poc / 16))], &[], None),
        );
        assert!(
            events
                .iter()
                .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[100])),
            "{poc}: {events:?}"
        );
    }
}
#[test]
fn missing_long_term_reference_and_low_poc_alias_are_not_delivered() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    let events = push(
        &mut r,
        101,
        long_slice(1, 1, &[], 1, &[], &[lt(2, None)], None),
    );
    assert!(events
        .iter()
        .any(|v| matches!(v, StreamEvent::VideoLost(_))));
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    for poc in 1..=16 {
        push(
            &mut r,
            100 + poc as u16,
            long_slice(poc % 16, 1, &[], 1, &[lt(0, Some(poc / 16))], &[], None),
        );
    }
    push(
        &mut r,
        117,
        long_slice(
            1,
            1,
            &[],
            1,
            &[lt(0, Some(1))],
            &[LongTerm {
                value: 0,
                used: false,
                cycles: Some(0),
            }],
            None,
        ),
    );
    let events = push(
        &mut r,
        118,
        long_slice(2, 1, &[], 1, &[], &[lt(0, None)], None),
    );
    assert!(
        events
            .iter()
            .any(|v| matches!(v, StreamEvent::VideoLost(_))),
        "{events:?}"
    );
}
#[test]
fn msb_cycles_accumulate_across_missing_flags_and_reset_at_the_explicit_group() {
    let entries = [(0, true), (1, true), (2, true)];
    let a = parser(&entries, 6, false).analyze(&long_slice(
        3,
        1,
        &[],
        3,
        &[lt(0, Some(2)), lt(1, None), lt(2, Some(1))],
        &[lt(3, Some(1)), lt(4, None), lt(5, Some(1))],
        None,
    ));
    assert_eq!(
        a.picture_references(),
        &[
            PictureReference::LongTerm {
                lsb: 0,
                msb_cycles: Some(2)
            },
            PictureReference::LongTerm {
                lsb: 1,
                msb_cycles: None
            },
            PictureReference::LongTerm {
                lsb: 2,
                msb_cycles: Some(3)
            },
            PictureReference::LongTerm {
                lsb: 3,
                msb_cycles: Some(1)
            },
            PictureReference::LongTerm {
                lsb: 4,
                msb_cycles: None
            },
            PictureReference::LongTerm {
                lsb: 5,
                msb_cycles: Some(2)
            }
        ]
    );
}
#[test]
fn invalid_indices_counts_cycle_overflow_and_unknown_extensions_keep_unknown() {
    let entries = [(0, true), (1, true), (2, true)];
    let p = parser(&entries, 1, false);
    for bytes in [
        long_slice(3, 1, &[], 3, &[lt(3, None)], &[], None),
        long_slice(
            3,
            1,
            &[],
            3,
            &[],
            &[lt(0, Some(u32::MAX - 1)), lt(1, Some(2))],
            None,
        ),
    ] {
        assert_eq!(p.analyze(&bytes).dependency, Dependency::Unknown);
    }
    let p = parser(&vec![(0, true); 33], 1, false);
    assert_eq!(
        p.analyze(&long_slice(3, 1, &[], 33, &[], &[], None))
            .dependency,
        Dependency::Unknown
    );
    let mut w = hevc::prefix(0);
    w.ue(0);
    for _ in 0..4 {
        w.flag(false);
    }
    w.flag(true);
    w.bits(0x40, 8);
    let mut header = w.nal(33);
    header.extend(hevc::pps(0, 0, 1, false));
    assert_eq!(
        Bitstream::new(Codec::Hevc, &header)
            .analyze(&hevc::slice(0, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Unknown
    );
}
#[test]
fn range_profile_four_and_depth_scaled_sao_are_valid() {
    let mut header = sps_long_options(&[], true, 4, 12);
    header.extend(range_pps(false, 1, 2));
    assert_eq!(
        Bitstream::new(Codec::Hevc, &header)
            .analyze(&long_slice(3, 1, &[(0, true)], 0, &[], &[], None))
            .dependency,
        Dependency::Previous(1)
    );
}
#[test]
fn intra_pictures_keep_the_long_term_rps_for_the_next_inter_picture() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    push(
        &mut r,
        101,
        long_slice(1, 1, &[], 1, &[lt(0, Some(0))], &[], None),
    );
    let events = push(
        &mut r,
        102,
        long_slice(2, 2, &[], 1, &[lt(0, Some(0))], &[], None),
    );
    assert!(events
        .iter()
        .any(|v| matches!(v,StreamEvent::Video(unit) if unit.independent)));
    let events = push(
        &mut r,
        103,
        long_slice(3, 1, &[], 1, &[lt(0, Some(0))], &[], None),
    );
    assert!(
        events
            .iter()
            .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[100])),
        "{events:?}"
    );
}
#[test]
fn unused_short_term_entries_still_retain_the_picture_for_a_future_slice() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    push(
        &mut r,
        101,
        long_slice(1, 1, &[(0, true)], 1, &[], &[], None),
    );
    push(
        &mut r,
        102,
        long_slice(2, 1, &[(0, true), (0, false)], 1, &[], &[], None),
    );
    let events = push(
        &mut r,
        103,
        long_slice(3, 1, &[(2, true)], 1, &[], &[], None),
    );
    assert!(
        events
            .iter()
            .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[100])),
        "{events:?}"
    );
}
#[test]
fn the_current_picture_is_excluded_from_long_term_matching() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    let events = push(
        &mut r,
        101,
        long_slice(0, 1, &[], 1, &[lt(0, Some(0))], &[], None),
    );
    assert!(
        events
            .iter()
            .any(|v| matches!(v, StreamEvent::VideoLost(_))),
        "{events:?}"
    );
}
#[test]
fn dpb_overflow_enters_recovery_and_intra_can_resume_with_an_empty_rps() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    for poc in 1..=15 {
        let mut refs = vec![(0, false); poc];
        refs[0].1 = true;
        let events = push(
            &mut r,
            100 + poc as u16,
            long_slice(poc as u32, 1, &refs, 1, &[], &[], None),
        );
        assert!(
            events.iter().any(|v| matches!(v, StreamEvent::Video(_))),
            "{poc}: {events:?}"
        );
    }
    let mut refs = vec![(0, false); 16];
    refs[0].1 = true;
    let events = push(&mut r, 116, long_slice(0, 1, &refs, 1, &[], &[], None));
    assert!(events
        .iter()
        .any(|v| matches!(v, StreamEvent::Error(StreamError::Budget("HEVC DPB")))));
    let events = push(&mut r, 117, long_slice(1, 2, &[], 1, &[], &[], None));
    assert!(events
        .iter()
        .any(|v| matches!(v,StreamEvent::Video(unit) if unit.independent)));
}
#[test]
fn rejecting_an_old_long_term_frame_removes_it_and_configuration_starts_a_new_dpb() {
    let mut r = receiver();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    for poc in 1..=20 {
        push(
            &mut r,
            100 + poc as u16,
            long_slice(poc % 16, 1, &[], 1, &[lt(0, Some(poc / 16))], &[], None),
        );
    }
    r.decoder_rejected(100, Instant::now());
    let events = push(
        &mut r,
        121,
        long_slice(5, 1, &[], 1, &[lt(0, Some(1))], &[], None),
    );
    assert!(events
        .iter()
        .any(|v| matches!(v, StreamEvent::VideoLost(_))));
    r.configure(vec![VideoConfig {
        profile: 0,
        codec: Codec::Hevc,
        width: 128,
        height: 128,
        header: long_header(&[(0, true)], 1, false),
    }])
    .unwrap();
    let events = push(
        &mut r,
        122,
        long_slice(6, 1, &[], 1, &[lt(0, None)], &[], None),
    );
    assert!(events
        .iter()
        .any(|v| matches!(v, StreamEvent::VideoLost(_))));
}
#[test]
fn mixed_short_and_long_targets_resolve_to_one_unique_network_frame() {
    let mut r = receiver();
    r.configure(vec![VideoConfig {
        profile: 0,
        codec: Codec::Hevc,
        width: 128,
        height: 128,
        header: long_header(&[(0, true)], 2, false),
    }])
    .unwrap();
    push(&mut r, 100, long_slice(0, 2, &[], 1, &[], &[], None));
    let events = push(
        &mut r,
        101,
        long_slice(1, 0, &[(0, true)], 1, &[lt(0, Some(0))], &[], None),
    );
    assert!(
        events
            .iter()
            .any(|v| matches!(v,StreamEvent::Video(unit) if unit.references==[100])),
        "{events:?}"
    );
}
#[test]
fn parameter_rbsp_requires_a_trailing_stop_bit_after_complete_range_fields() {
    let mut pps = range_pps(false, 1, 0);
    let byte = pps.last_mut().unwrap();
    *byte &= *byte - 1;
    let mut header = sps_long(&[], true);
    header.extend(pps);
    assert_eq!(
        Bitstream::new(Codec::Hevc, &header)
            .analyze(&long_slice(3, 1, &[(0, true)], 0, &[], &[], None))
            .dependency,
        Dependency::Unknown
    );
}
