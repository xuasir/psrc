#[path = "support/h264.rs"]
mod h264;
use h264::*;
use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    video::{VideoFragment, VideoLimits, VideoReceiver},
    Codec, StreamEvent, VideoConfig,
};
use std::time::Instant;
fn receiver(s: &Sps, p: &Pps) -> VideoReceiver {
    VideoReceiver::new(
        VideoLimits::default(),
        vec![VideoConfig {
            profile: 0,
            codec: Codec::H264,
            width: 64,
            height: 128,
            header: header(s, p),
        }],
    )
    .unwrap()
}
fn push(r: &mut VideoReceiver, frame: u16, data: Vec<u8>) -> Vec<StreamEvent> {
    let mut shard = vec![0, 0];
    shard.extend(data);
    r.push(
        VideoFragment {
            frame,
            unit: 0,
            total: 1,
            fec: 0,
            profile: 0,
            codec: Codec::H264,
            wire_codec: 0,
            data: shard,
        },
        Instant::now(),
    )
    .unwrap()
}
fn refs(events: &[StreamEvent]) -> Vec<u16> {
    events
        .iter()
        .find_map(|e| {
            if let StreamEvent::Video(v) = e {
                Some(v.references.clone())
            } else {
                None
            }
        })
        .unwrap_or_else(|| panic!("{events:?}"))
}
fn field(mut slice: Slice, bottom: bool) -> Slice {
    slice.field = Some(bottom);
    slice
}
#[test]
fn complementary_idr_fields_share_one_slot_and_p_fields_select_same_parity() {
    let s = Sps {
        progressive: false,
        refs: 1,
        ..Sps::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    assert!(refs(&push(
        &mut r,
        100,
        slice(&s, &p, &field(Slice::idr(), false))
    ))
    .is_empty());
    let mut bottom = field(Slice::idr(), true);
    bottom.poc = 1;
    assert!(refs(&push(&mut r, 101, slice(&s, &p, &bottom))).is_empty());
    assert_eq!(
        refs(&push(
            &mut r,
            102,
            slice(&s, &p, &field(Slice::p(1, 2), false))
        )),
        [100]
    );
    assert_eq!(
        refs(&push(
            &mut r,
            103,
            slice(&s, &p, &field(Slice::p(1, 3), true))
        )),
        [102]
    );
}
#[test]
fn mbaff_frame_accepts_macroblock_pair_addresses_and_preserves_references() {
    let s = Sps {
        progressive: false,
        mbaff: true,
        ..Sps::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    refs(&push(&mut r, 100, slice(&s, &p, &Slice::idr())));
    let mut bytes = slice(&s, &p, &Slice::p(1, 2));
    let mut nonfirst = Slice::p(1, 2);
    nonfirst.first_mb = 15;
    bytes.extend(slice(&s, &p, &nonfirst));
    assert_eq!(refs(&push(&mut r, 101, bytes)), [100]);
}
#[test]
fn fmo_disperse_requires_every_nonempty_group_start_and_accepts_aso_order() {
    let s = Sps::default();
    let p = Pps {
        groups: Some(Groups::Dispersed(2)),
        ..Pps::default()
    };
    let parser = Bitstream::new(Codec::H264, &header(&s, &p));
    let first = slice(&s, &p, &Slice::idr());
    assert_eq!(parser.analyze(&first).dependency, Dependency::Unknown);
    let mut other = Slice::idr();
    other.first_mb = 1;
    let mut bytes = slice(&s, &p, &other);
    bytes.extend(first);
    assert_eq!(parser.analyze(&bytes).dependency, Dependency::Independent);
}
#[test]
fn gaps_create_unavailable_short_slots_and_explicit_long_reference_stays_valid() {
    let s = Sps {
        gaps: true,
        ..Sps::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    let mut idr = Slice::idr();
    idr.idr_long = true;
    refs(&push(&mut r, 100, slice(&s, &p, &idr)));
    let mut current = Slice::p(3, 6);
    current.lists[0] = vec![(2, 0)];
    assert_eq!(refs(&push(&mut r, 101, slice(&s, &p, &current))), [100]);
    let mut unavailable = Slice::p(4, 8);
    unavailable.lists[0] = vec![(0, 1)];
    let events = push(&mut r, 102, slice(&s, &p, &unavailable));
    assert!(events.iter().all(|e| !matches!(e, StreamEvent::Video(_))));
    assert!(events
        .iter()
        .any(|e| matches!(e, StreamEvent::VideoLost(_))));
}
fn idr_pair(r: &mut VideoReceiver, s: &Sps, p: &Pps, base: u16, long: bool) {
    let mut first = field(Slice::idr(), false);
    first.idr_long = long;
    refs(&push(r, base, slice(s, p, &first)));
    let mut second = field(Slice::idr(), true);
    second.poc = 1;
    second.idr_long = long;
    refs(&push(r, base + 1, slice(s, p, &second)));
}
fn lost(events: &[StreamEvent]) {
    assert!(
        events.iter().all(|e| !matches!(e, StreamEvent::Video(_))),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::VideoLost(_))),
        "{events:?}"
    );
}
#[test]
fn field_p_lists_alternate_parity_and_frame_references_need_both_fields() {
    let s = Sps {
        progressive: false,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, false);
    let mut top = field(Slice::p(1, 2), false);
    top.active = Some([2, 1]);
    assert_eq!(refs(&push(&mut r, 102, slice(&s, &p, &top))), [100, 101]);
    let bottom = field(Slice::p(1, 3), true);
    assert_eq!(refs(&push(&mut r, 103, slice(&s, &p, &bottom))), [101]);
    assert_eq!(
        refs(&push(&mut r, 104, slice(&s, &p, &Slice::p(2, 4)))),
        [102, 103]
    );
}
#[test]
fn field_modifications_use_same_and_opposite_pic_nums_across_wrap() {
    let s = Sps {
        progressive: false,
        gaps: true,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, true);
    let mut top = field(Slice::p(15, 14), false);
    top.lists[0] = vec![(2, 1)];
    assert_eq!(refs(&push(&mut r, 102, slice(&s, &p, &top))), [100]);
    let mut bottom = field(Slice::p(15, 15), true);
    bottom.lists[0] = vec![(2, 1)];
    assert_eq!(refs(&push(&mut r, 103, slice(&s, &p, &bottom))), [101]);
    let mut top = field(Slice::p(0, 0), false);
    top.active = Some([2, 1]);
    top.lists[0] = vec![(0, 1), (0, 0)];
    assert_eq!(refs(&push(&mut r, 104, slice(&s, &p, &top))), [102, 103]);
}
#[test]
fn reference_frame_expands_to_fields_and_b_fields_keep_decode_order_targets() {
    let s = Sps {
        progressive: false,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    refs(&push(&mut r, 100, slice(&s, &p, &Slice::idr())));
    assert_eq!(
        refs(&push(&mut r, 101, slice(&s, &p, &Slice::p(1, 4)))),
        [100]
    );
    let mut top = field(Slice::b(2, 2), false);
    top.active = Some([2, 2]);
    assert_eq!(refs(&push(&mut r, 102, slice(&s, &p, &top))), [100, 101]);
    assert_eq!(
        refs(&push(
            &mut r,
            103,
            slice(&s, &p, &field(Slice::b(2, 3), true))
        )),
        [100, 101]
    );
}
#[test]
fn field_mmco_short_to_long_and_forget_long_preserve_other_polarity() {
    let s = Sps {
        progressive: false,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, false);
    let mut top = field(Slice::p(1, 2), false);
    top.mmco = Some(vec![(4, 1, 0), (3, 1, 0)]);
    assert_eq!(refs(&push(&mut r, 102, slice(&s, &p, &top))), [100]);
    let mut bottom = field(Slice::p(1, 3), true);
    bottom.mmco = Some(vec![(3, 1, 0)]);
    assert_eq!(refs(&push(&mut r, 103, slice(&s, &p, &bottom))), [101]);
    let mut top = field(Slice::p(2, 4), false);
    top.lists[0] = vec![(2, 1)];
    top.mmco = Some(vec![(2, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 104, slice(&s, &p, &top))), [100]);
    let mut bottom = field(Slice::p(2, 5), true);
    bottom.lists[0] = vec![(2, 0)];
    assert_eq!(refs(&push(&mut r, 105, slice(&s, &p, &bottom))), [100]);
    let mut top = field(Slice::p(3, 6), false);
    top.lists[0] = vec![(2, 0)];
    lost(&push(&mut r, 106, slice(&s, &p, &top)));
}
#[test]
fn field_mmco_forget_short_makes_incomplete_pair_unavailable_to_frame_slice() {
    let s = Sps {
        progressive: false,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, false);
    let mut top = field(Slice::p(1, 2), false);
    top.mmco = Some(vec![(1, 1, 0)]);
    refs(&push(&mut r, 102, slice(&s, &p, &top)));
    refs(&push(
        &mut r,
        103,
        slice(&s, &p, &field(Slice::p(1, 3), true)),
    ));
    let mut frame = Slice::p(2, 4);
    frame.lists[0] = vec![(0, 1)];
    lost(&push(&mut r, 104, slice(&s, &p, &frame)));
}
#[test]
fn current_long_fields_share_index_and_reset_field_rebases_anchor() {
    let s = Sps {
        progressive: false,
        refs: 1,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, true);
    let mut top = field(Slice::p(1, 2), false);
    top.mmco = Some(vec![(6, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 102, slice(&s, &p, &top))), [100]);
    let mut bottom = field(Slice::p(1, 3), true);
    bottom.mmco = Some(vec![(6, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 103, slice(&s, &p, &bottom))), [102]);
    let mut top = field(Slice::p(2, 4), false);
    top.lists[0] = vec![(2, 1)];
    top.mmco = Some(vec![(5, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 104, slice(&s, &p, &top))), [102]);
    assert_eq!(
        refs(&push(
            &mut r,
            105,
            slice(&s, &p, &field(Slice::p(1, 1), true))
        )),
        [104]
    );
}
#[test]
fn field_poc_type_one_bottom_offset_and_all_three_modes_are_known() {
    for poc_type in 0..=2 {
        let s = Sps {
            progressive: false,
            poc_type,
            poc_bottom: 1,
            ..Default::default()
        };
        let p = Pps {
            bottom: true,
            ..Default::default()
        };
        let mut r = receiver(&s, &p);
        idr_pair(&mut r, &s, &p, 100, false);
        refs(&push(
            &mut r,
            102,
            slice(&s, &p, &field(Slice::p(1, 4), false)),
        ));
        refs(&push(
            &mut r,
            103,
            slice(&s, &p, &field(Slice::p(1, 5), true)),
        ));
        let expected = if poc_type == 2 {
            vec![102, 103]
        } else {
            vec![100, 102]
        };
        assert_eq!(
            refs(&push(
                &mut r,
                104,
                slice(&s, &p, &field(Slice::b(2, 2), false))
            )),
            expected,
            "poc_type={poc_type}"
        );
    }
}
#[test]
fn fmo_static_types_and_seven_groups_enforce_actual_group_starts() {
    let s = Sps::default();
    for (groups, starts) in [
        (Groups::Runs(vec![1, 2]), vec![0, 1]),
        (Groups::Dispersed(8), vec![0, 1, 2, 3, 4, 5, 6, 7]),
        (Groups::Rectangles(vec![(5, 10)]), vec![0, 5]),
        (
            Groups::Explicit {
                count: 3,
                ids: (0..16).map(|i| i % 3).collect(),
            },
            vec![0, 1, 2],
        ),
    ] {
        let p = Pps {
            groups: Some(groups),
            ..Default::default()
        };
        let parser = Bitstream::new(Codec::H264, &header(&s, &p));
        let mut bytes = Vec::new();
        for &start in starts.iter().rev() {
            let mut current = Slice::idr();
            current.first_mb = start;
            bytes.extend(slice(&s, &p, &current));
        }
        assert_eq!(parser.analyze(&bytes).dependency, Dependency::Independent);
        let mut first = Slice::idr();
        first.first_mb = starts[0];
        assert_eq!(
            parser.analyze(&slice(&s, &p, &first)).dependency,
            Dependency::Unknown
        );
    }
}
#[test]
fn dynamic_fmo_types_directions_and_zero_full_cycle_are_bounded() {
    let s = Sps::default();
    for kind in 3..=5 {
        for direction in [false, true] {
            let p = Pps {
                groups: Some(Groups::Changing {
                    kind,
                    direction,
                    rate: 3,
                }),
                ..Default::default()
            };
            let parser = Bitstream::new(Codec::H264, &header(&s, &p));
            let starts = match (kind, direction) {
                (3, false) => vec![0, 5],
                (3, true) => vec![0, 1],
                (4, false) => vec![0, 6],
                (4, true) => vec![0, 10],
                (5, false) => vec![0, 2],
                _ => vec![0, 3],
            };
            let mut bytes = Vec::new();
            for start in starts {
                let mut current = Slice::idr();
                current.first_mb = start;
                current.change_cycle = 2;
                bytes.extend(slice(&s, &p, &current));
            }
            assert_eq!(
                parser.analyze(&bytes).dependency,
                Dependency::Independent,
                "kind={kind},dir={direction}"
            );
            for cycle in [0, 6] {
                let mut current = Slice::idr();
                current.change_cycle = cycle;
                assert_eq!(
                    parser.analyze(&slice(&s, &p, &current)).dependency,
                    Dependency::Independent
                );
            }
            let mut invalid = Slice::idr();
            invalid.change_cycle = 7;
            assert_eq!(
                parser.analyze(&slice(&s, &p, &invalid)).dependency,
                Dependency::Unknown
            );
            invalid.change_cycle = 3;
            bytes.extend(slice(&s, &p, &invalid));
            assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
        }
    }
}
#[test]
fn fmo_field_mbaff_and_interlaced_frame_addresses_select_map_units() {
    for (mbaff, field_mode, second_start) in
        [(true, None, 5), (false, None, 9), (false, Some(false), 5)]
    {
        let s = Sps {
            progressive: false,
            mbaff,
            ..Default::default()
        };
        let p = Pps {
            groups: Some(Groups::Rectangles(vec![(5, 10)])),
            ..Default::default()
        };
        let parser = Bitstream::new(Codec::H264, &header(&s, &p));
        let mut current = Slice::idr();
        current.field = field_mode;
        let mut bytes = slice(&s, &p, &current);
        current.first_mb = second_start;
        bytes.extend(slice(&s, &p, &current));
        assert_eq!(parser.analyze(&bytes).dependency, Dependency::Independent);
        current.first_mb = if field_mode.is_some() || mbaff {
            16
        } else {
            32
        };
        bytes.extend(slice(&s, &p, &current));
        assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
    }
}
#[test]
fn malformed_fmo_maps_rectangles_and_explicit_ids_keep_unknown() {
    let s = Sps::default();
    let data = slice(&s, &Pps::default(), &Slice::idr());
    for groups in [
        Groups::Runs(vec![17, 1]),
        Groups::Rectangles(vec![(7, 8)]),
        Groups::Explicit {
            count: 3,
            ids: vec![3; 16],
        },
        Groups::Explicit {
            count: 2,
            ids: vec![0; 15],
        },
    ] {
        let p = Pps {
            groups: Some(groups),
            ..Default::default()
        };
        assert_eq!(
            Bitstream::new(Codec::H264, &header(&s, &p))
                .analyze(&data)
                .dependency,
            Dependency::Unknown
        );
    }
}
#[test]
fn gaps_wrap_and_large_modulus_keep_long_target_and_never_alias_placeholders() {
    for poc_type in 0..=2 {
        let s = Sps {
            gaps: true,
            poc_type,
            refs: 2,
            frame_bits: 16,
            ..Default::default()
        };
        let p = Pps::default();
        let mut r = receiver(&s, &p);
        let mut idr = Slice::idr();
        idr.idr_long = true;
        refs(&push(&mut r, 65534, slice(&s, &p, &idr)));
        let mut current = Slice::p(65535, 14);
        current.lists[0] = vec![(2, 0)];
        assert_eq!(refs(&push(&mut r, 65535, slice(&s, &p, &current))), [65534]);
        let mut next = Slice::p(0, 0);
        next.lists[0] = vec![(2, 0)];
        assert_eq!(refs(&push(&mut r, 0, slice(&s, &p, &next))), [65534]);
    }
}
#[test]
fn gaps_b_picture_can_use_fully_modified_known_long_lists() {
    let s = Sps {
        gaps: true,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    let mut idr = Slice::idr();
    idr.idr_long = true;
    refs(&push(&mut r, 100, slice(&s, &p, &idr)));
    let mut current = Slice::b(3, 6);
    current.lists = [vec![(2, 0)], vec![(2, 0)]];
    assert_eq!(refs(&push(&mut r, 101, slice(&s, &p, &current))), [100]);
}
#[test]
fn field_rejection_configuration_and_mixed_unit_rebuild_only_valid_history() {
    let s = Sps {
        progressive: false,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    idr_pair(&mut r, &s, &p, 100, false);
    r.decoder_rejected(100, Instant::now());
    lost(&push(
        &mut r,
        102,
        slice(&s, &p, &field(Slice::p(1, 2), false)),
    ));
    let mut bytes = slice(&s, &p, &field(Slice::idr(), false));
    bytes.extend(slice(&s, &p, &field(Slice::idr(), true)));
    lost(&push(&mut r, 103, bytes));
    idr_pair(&mut r, &s, &p, 104, false);
    assert_eq!(
        refs(&push(
            &mut r,
            106,
            slice(&s, &p, &field(Slice::p(1, 2), false))
        )),
        [104]
    );
    r.configure(vec![VideoConfig {
        profile: 0,
        codec: Codec::H264,
        width: 64,
        height: 128,
        header: header(&s, &p),
    }])
    .unwrap();
    lost(&push(
        &mut r,
        107,
        slice(&s, &p, &field(Slice::p(1, 2), true)),
    ));
}
