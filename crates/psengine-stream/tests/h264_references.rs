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
            height: 64,
            header: header(s, p),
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
            codec: Codec::H264,
            wire_codec: 0,
            data,
        },
        Instant::now(),
    )
    .unwrap()
}
fn refs(events: &[StreamEvent]) -> Vec<u16> {
    events
        .iter()
        .find_map(|e| match e {
            StreamEvent::Video(v) => Some(v.references.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{events:?}"))
}
#[test]
fn standard_parameters_select_picture_identity_instead_of_network_distance() {
    let s = Sps::default();
    let p = Pps::default();
    let parser = Bitstream::new(Codec::H264, &header(&s, &p));
    assert_eq!(
        parser.analyze(&slice(&s, &p, &Slice::p(1, 2))).dependency,
        Dependency::PictureOrder
    );
}
#[test]
fn complete_non_idr_intra_starts_the_reference_chain() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    // RP 的恢复 I 图片可保留编码帧号，网络帧号沿独立序列推进。
    let bytes = slice(&s, &p, &Slice::intra(7, 14));
    let events = push(&mut r, 100, bytes.clone());
    let video = events
        .iter()
        .find_map(|e| match e {
            StreamEvent::Video(v) => Some(v),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{events:?}"));
    assert!(video.independent);
    assert!(video.references.is_empty());
    assert_eq!(video.data, bytes);
    assert_eq!(
        refs(&push(&mut r, 101, slice(&s, &p, &Slice::p(8, 0)))),
        [100]
    );
}
#[test]
fn ffmpeg_non_idr_intra_access_unit_starts_with_unchanged_encoded_bytes() {
    let bytes = include_bytes!("fixtures/h264-non-idr-intra.h264");
    let parser = Bitstream::new(Codec::H264, bytes);
    assert_eq!(parser.analyze(bytes).dependency, Dependency::Independent);
    let mut r = VideoReceiver::new(
        VideoLimits::default(),
        vec![VideoConfig {
            profile: 0,
            codec: Codec::H264,
            width: 128,
            height: 72,
            header: bytes.to_vec(),
        }],
    )
    .unwrap();
    let events = push(&mut r, 40, bytes.to_vec());
    let video = events
        .iter()
        .find_map(|e| match e {
            StreamEvent::Video(v) => Some(v),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{events:?}"));
    assert!(video.independent);
    assert!(video.references.is_empty());
    assert_eq!(video.data, bytes);
    assert!(events
        .iter()
        .all(|e| !matches!(e, StreamEvent::Error(_) | StreamEvent::RequestIdr)));
}
#[test]
fn complete_intra_restores_after_decode_rejection_and_keeps_old_refs_unavailable() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    let now = Instant::now();
    assert!(r
        .decoder_rejected(100, now)
        .contains(&StreamEvent::RequestIdr));
    lost(&push(&mut r, 101, slice(&s, &p, &Slice::p(1, 2))));
    assert!(refs(&push(&mut r, 102, slice(&s, &p, &Slice::intra(2, 4)))).is_empty());
    assert!(r.tick(now + std::time::Duration::from_secs(1)).is_empty());
    assert_eq!(
        refs(&push(&mut r, 103, slice(&s, &p, &Slice::p(3, 6)))),
        [102]
    );
    let mut old = Slice::p(4, 8);
    old.lists[0] = vec![(0, 3)];
    lost(&push(&mut r, 104, slice(&s, &p, &old)));
}
#[test]
fn zero_reference_parameter_uses_a_single_slot_sliding_window() {
    let s = Sps {
        refs: 0,
        ..Default::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    assert!(refs(&push(&mut r, 40, slice(&s, &p, &Slice::idr()))).is_empty());
    assert_eq!(
        refs(&push(&mut r, 41, slice(&s, &p, &Slice::p(1, 2)))),
        [40]
    );
    assert_eq!(
        refs(&push(&mut r, 42, slice(&s, &p, &Slice::p(2, 4)))),
        [41]
    );
    let mut current = Slice::p(3, 6);
    current.lists[0] = vec![(0, 2)];
    let events = push(&mut r, 43, slice(&s, &p, &current));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::VideoLost(_))),
        "{events:?}"
    );
    assert!(events.iter().all(|e| !matches!(e, StreamEvent::Video(_))));
}
#[test]
fn native_all_intra_sample_passes_shared_receiver_repeatedly() {
    let data = include_bytes!("../../../iosapp/PSRCTests/Fixtures/h264.h264");
    assert_eq!(
        Bitstream::new(Codec::H264, data).analyze(data).dependency,
        Dependency::Independent
    );
    let mut r = VideoReceiver::new(
        VideoLimits::default(),
        vec![VideoConfig {
            profile: 0,
            codec: Codec::H264,
            width: 128,
            height: 72,
            header: data.to_vec(),
        }],
    )
    .unwrap();
    for frame in 1..=4 {
        let events = push(&mut r, frame, data.to_vec());
        assert!(
            events
                .iter()
                .any(|e| matches!(e, StreamEvent::Video(v) if v.independent && v.data == data)),
            "{events:?}"
        );
        assert!(events
            .iter()
            .all(|e| !matches!(e, StreamEvent::VideoLost(_) | StreamEvent::Error(_))));
    }
}
#[test]
fn b_lists_include_past_and_future_poc_in_decode_order() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    assert_eq!(
        refs(&push(&mut r, 101, slice(&s, &p, &Slice::p(1, 4)))),
        [100]
    );
    assert_eq!(
        refs(&push(&mut r, 102, slice(&s, &p, &Slice::b(2, 2)))),
        [100, 101]
    );
}
#[test]
fn long_term_reference_survives_more_than_sixteen_network_frames() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    let mut idr = Slice::idr();
    idr.idr_long = true;
    push(&mut r, 100, slice(&s, &p, &idr));
    for i in 1..=20 {
        refs(&push(
            &mut r,
            100 + i,
            slice(&s, &p, &Slice::intra((i % 16) as u32, (i * 2 % 16) as u32)),
        ));
    }
    let mut current = Slice::p(5, 10);
    current.lists[0] = vec![(2, 0)];
    assert_eq!(refs(&push(&mut r, 121, slice(&s, &p, &current))), [100]);
}
#[test]
fn mmco_converts_short_picture_to_long_index_atomically() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 10, slice(&s, &p, &Slice::idr()));
    let mut current = Slice::p(1, 2);
    current.mmco = Some(vec![(4, 1, 0), (3, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 11, slice(&s, &p, &current))), [10]);
    let mut current = Slice::p(2, 4);
    current.lists[0] = vec![(2, 0)];
    assert_eq!(refs(&push(&mut r, 12, slice(&s, &p, &current))), [10]);
}
#[test]
fn missing_pps_and_conflicting_picture_headers_have_unknown_dependency() {
    let s = Sps::default();
    let p = Pps::default();
    let parser = Bitstream::new(Codec::H264, &header(&s, &p));
    let mut current = Slice::p(1, 2);
    current.pps = 1;
    assert_eq!(
        parser.analyze(&slice(&s, &p, &current)).dependency,
        Dependency::Unknown
    );
    let mut data = slice(&s, &p, &Slice::p(1, 2));
    current.pps = 0;
    current.frame = 2;
    current.first_mb = 1;
    data.extend(slice(&s, &p, &current));
    assert_eq!(parser.analyze(&data).dependency, Dependency::Unknown);
}
#[test]
fn multiple_active_references_follow_cumulative_subtract_and_add_modifications() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    push(&mut r, 101, slice(&s, &p, &Slice::p(1, 2)));
    let mut current = Slice::p(2, 4);
    current.active = Some([2, 1]);
    current.lists[0] = vec![(0, 1), (1, 0)];
    assert_eq!(
        refs(&push(&mut r, 102, slice(&s, &p, &current))),
        [100, 101]
    );
    let mut current = Slice::p(3, 6);
    current.active = Some([2, 1]);
    current.lists[0] = vec![(0, 2), (1, 15)];
    // 两个活动位置允许重复引用，输出网络引用集合去重。
    assert_eq!(refs(&push(&mut r, 103, slice(&s, &p, &current))), [100]);
}
#[test]
fn different_slice_lists_merge_required_references_and_preserve_encoded_bytes() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    push(&mut r, 101, slice(&s, &p, &Slice::p(1, 2)));
    let mut current = Slice::p(2, 4);
    current.lists[0] = vec![(0, 1)];
    let mut bytes = slice(&s, &p, &current);
    current.first_mb = 1;
    current.lists[0].clear();
    bytes.extend(slice(&s, &p, &current));
    let events = push(&mut r, 102, bytes.clone());
    assert_eq!(refs(&events), [100, 101]);
    assert!(events
        .iter()
        .any(|e| matches!(e, StreamEvent::Video(v) if v.data == bytes && !v.repaired)));
    let parser = Bitstream::new(Codec::H264, &header(&s, &p));
    current.mmco = Some(vec![(5, 0, 0)]);
    bytes.extend(slice(&s, &p, &current));
    assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
}
#[test]
fn weighted_prediction_and_cabac_locate_marking_for_p_and_b_slices() {
    let s = Sps::default();
    let p = Pps {
        weighted: true,
        bipred: 1,
        cabac: true,
        ..Pps::default()
    };
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    assert_eq!(
        refs(&push(&mut r, 101, slice(&s, &p, &Slice::p(1, 4)))),
        [100]
    );
    assert_eq!(
        refs(&push(&mut r, 102, slice(&s, &p, &Slice::b(2, 2)))),
        [100, 101]
    );
    assert_eq!(
        refs(&push(&mut r, 103, slice(&s, &p, &Slice::p(2, 6)))),
        [101]
    );
}
#[test]
fn frame_number_and_three_poc_modes_wrap_independently_of_network_sequence() {
    for poc_type in 0..=2 {
        let s = Sps {
            poc_type,
            refs: 2,
            ..Sps::default()
        };
        let p = Pps::default();
        let mut r = receiver(&s, &p);
        push(&mut r, 65530, slice(&s, &p, &Slice::idr()));
        for i in 1u16..=20 {
            assert_eq!(
                refs(&push(
                    &mut r,
                    65530u16.wrapping_add(i),
                    slice(&s, &p, &Slice::p((i % 16) as u32, (i * 2 % 16) as u32))
                )),
                [65530u16.wrapping_add(i - 1)]
            );
        }
    }
}
#[test]
fn poc_type_one_signed_delta_and_nonreference_offset_order_b_lists() {
    let s = Sps {
        poc_type: 1,
        ..Sps::default()
    };
    let p = Pps {
        bottom: true,
        ..Pps::default()
    };
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    let mut future = Slice::p(1, 0);
    future.delta = [2, 1];
    push(&mut r, 101, slice(&s, &p, &future));
    let mut between = Slice::b(2, 0);
    between.delta = [1, -1];
    assert_eq!(
        refs(&push(&mut r, 102, slice(&s, &p, &between))),
        [100, 101]
    );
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
fn sliding_window_removes_old_short_reference_and_idr_restores_after_failure() {
    let s = Sps {
        refs: 2,
        ..Sps::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    push(&mut r, 101, slice(&s, &p, &Slice::p(1, 2)));
    push(&mut r, 102, slice(&s, &p, &Slice::p(2, 4)));
    let mut removed = Slice::p(3, 6);
    removed.lists[0] = vec![(0, 2)];
    lost(&push(&mut r, 103, slice(&s, &p, &removed)));
    assert!(refs(&push(&mut r, 104, slice(&s, &p, &Slice::intra(4, 8)))).is_empty());
    assert!(refs(&push(&mut r, 105, slice(&s, &p, &Slice::idr()))).is_empty());
    assert_eq!(
        refs(&push(&mut r, 106, slice(&s, &p, &Slice::p(1, 2)))),
        [105]
    );
}
#[test]
fn mmco_current_long_replaces_index_and_forget_long_removes_it() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    let mut idr = Slice::idr();
    idr.idr_long = true;
    push(&mut r, 10, slice(&s, &p, &idr));
    let mut current = Slice::p(1, 2);
    current.mmco = Some(vec![(6, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 11, slice(&s, &p, &current))), [10]);
    let mut current = Slice::p(2, 4);
    current.lists[0] = vec![(2, 0)];
    current.mmco = Some(vec![(2, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 12, slice(&s, &p, &current))), [11]);
    let mut current = Slice::p(3, 6);
    current.lists[0] = vec![(2, 0)];
    lost(&push(&mut r, 13, slice(&s, &p, &current)));
}
#[test]
fn mmco_forget_short_and_long_limit_remove_exact_targets() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 10, slice(&s, &p, &Slice::idr()));
    push(&mut r, 11, slice(&s, &p, &Slice::p(1, 2)));
    let mut current = Slice::p(2, 4);
    current.mmco = Some(vec![(1, 1, 0), (4, 1, 0), (6, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 12, slice(&s, &p, &current))), [11]);
    let mut current = Slice::p(3, 6);
    current.lists[0] = vec![(2, 0)];
    current.mmco = Some(vec![(4, 0, 0)]);
    assert_eq!(refs(&push(&mut r, 13, slice(&s, &p, &current))), [12]);
    let mut current = Slice::p(4, 8);
    current.lists[0] = vec![(2, 0)];
    lost(&push(&mut r, 14, slice(&s, &p, &current)));
}
#[test]
fn mmco_reset_rebases_current_frame_number_and_poc() {
    for poc_type in 0..=2 {
        let s = Sps {
            poc_type,
            ..Sps::default()
        };
        let p = Pps::default();
        let mut r = receiver(&s, &p);
        push(&mut r, 10, slice(&s, &p, &Slice::idr()));
        push(&mut r, 11, slice(&s, &p, &Slice::p(1, 2)));
        let mut reset = Slice::p(2, 4);
        reset.mmco = Some(vec![(5, 0, 0)]);
        assert_eq!(refs(&push(&mut r, 12, slice(&s, &p, &reset))), [11]);
        assert_eq!(
            refs(&push(&mut r, 13, slice(&s, &p, &Slice::p(1, 2)))),
            [12]
        );
    }
}
#[test]
fn adaptive_dpb_overflow_and_invalid_marking_enter_recovery() {
    let s = Sps {
        refs: 2,
        ..Sps::default()
    };
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 10, slice(&s, &p, &Slice::idr()));
    push(&mut r, 11, slice(&s, &p, &Slice::p(1, 2)));
    let mut overflow = Slice::p(2, 4);
    overflow.mmco = Some(vec![]);
    let events = push(&mut r, 12, slice(&s, &p, &overflow));
    lost(&events);
    assert!(events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(psengine_stream::StreamError::Budget(_))
    )));
    push(&mut r, 13, slice(&s, &p, &Slice::idr()));
    let mut invalid = Slice::p(1, 2);
    invalid.mmco = Some(vec![(4, 1, 0), (6, 0, 0), (6, 0, 0)]);
    lost(&push(&mut r, 14, slice(&s, &p, &invalid)));
}
#[test]
fn decoder_rejection_configuration_and_frame_number_gap_reset_history() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 10, slice(&s, &p, &Slice::idr()));
    r.decoder_rejected(10, Instant::now());
    lost(&push(&mut r, 11, slice(&s, &p, &Slice::p(1, 2))));
    push(&mut r, 12, slice(&s, &p, &Slice::idr()));
    lost(&push(&mut r, 13, slice(&s, &p, &Slice::p(2, 4))));
    r.configure(vec![VideoConfig {
        profile: 0,
        codec: Codec::H264,
        width: 64,
        height: 64,
        header: header(&s, &p),
    }])
    .unwrap();
    lost(&push(&mut r, 20, slice(&s, &p, &Slice::p(1, 2))));
    push(&mut r, 21, slice(&s, &p, &Slice::idr()));
    assert_eq!(
        refs(&push(&mut r, 22, slice(&s, &p, &Slice::p(1, 2)))),
        [21]
    );
}
#[test]
fn parameter_conflicts_truncation_and_frame_geometry_have_bounded_semantics() {
    let s = Sps::default();
    let p = Pps::default();
    let data = slice(&s, &p, &Slice::idr());
    let mut conflict = header(&s, &p);
    conflict.extend(sps(&Sps {
        refs: 3,
        ..s.clone()
    }));
    assert_eq!(
        Bitstream::new(Codec::H264, &conflict)
            .analyze(&data)
            .dependency,
        Dependency::Unknown
    );
    let truncated = pps(&p);
    for count in 5..truncated.len() {
        let mut h = sps(&s);
        h.extend(&truncated[..count]);
        assert_eq!(
            Bitstream::new(Codec::H264, &h).analyze(&data).dependency,
            Dependency::Unknown
        );
    }
    let mut malformed = header(&s, &p);
    malformed.push(0x80);
    assert_eq!(
        Bitstream::new(Codec::H264, &malformed)
            .analyze(&data)
            .dependency,
        Dependency::Unknown
    );
    let field = Sps {
        progressive: false,
        ..s.clone()
    };
    assert_eq!(
        Bitstream::new(Codec::H264, &header(&field, &p))
            .analyze(&slice(&field, &p, &Slice::idr()))
            .dependency,
        Dependency::Independent
    );
    let parser = Bitstream::new(Codec::H264, &header(&s, &p));
    let excessive = data.repeat(257);
    assert_eq!(parser.analyze(&excessive).dependency, Dependency::Unknown);
}
#[test]
fn original_main_profile_header_and_slices_also_parse_standard_h264_metadata() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("vectors/bitstream-original.json")).unwrap();
    let rows: Vec<_> = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["test"] == "bitstream/bitstream_parse_h264" && e["kind"] != "coverage")
        .collect();
    let decode = |e: &serde_json::Value| {
        e["input"]
            .as_str()
            .unwrap()
            .as_bytes()
            .chunks_exact(2)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
            .collect::<Vec<_>>()
    };
    let parser = Bitstream::new(Codec::H264, &decode(rows[0]));
    for row in &rows[1..] {
        let expected = if row["type"] == 1 {
            Dependency::Independent
        } else {
            Dependency::PictureOrder
        };
        assert_eq!(parser.analyze(&decode(row)).dependency, expected);
    }
}
#[test]
fn nonreference_b_picture_keeps_the_previous_reference_poc_anchor() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 100, slice(&s, &p, &Slice::idr()));
    push(&mut r, 101, slice(&s, &p, &Slice::p(1, 6)));
    push(&mut r, 102, slice(&s, &p, &Slice::p(2, 12)));
    assert_eq!(
        refs(&push(&mut r, 103, slice(&s, &p, &Slice::b(3, 4)))),
        [102, 101]
    );
    let mut current = Slice::p(3, 6);
    current.mmco = Some(vec![(1, 1, 0)]);
    push(&mut r, 104, slice(&s, &p, &current));
    let mut current = Slice::b(4, 8);
    current.active = Some([2, 1]);
    assert_eq!(
        refs(&push(&mut r, 105, slice(&s, &p, &current))),
        [104, 100, 102]
    );
}
#[test]
fn high_profile_scaling_pps_extension_and_pps_before_sps_have_valid_identity() {
    let mut w = Writer::default();
    w.bits(100, 8);
    w.bits(0, 8);
    w.bits(30, 8);
    w.ue(2);
    w.ue(1);
    w.ue(0);
    w.ue(0);
    w.flag(false);
    w.flag(true);
    for i in 0..8 {
        w.flag(i == 0);
        if i == 0 {
            for _ in 0..16 {
                w.se(0);
            }
        }
    }
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.ue(4);
    w.flag(false);
    w.ue(3);
    w.ue(3);
    w.flag(true);
    w.flag(true);
    w.flag(false);
    w.flag(false);
    let sequence = w.nal(0x67);
    let mut w = Writer::default();
    w.ue(1);
    w.ue(2);
    w.flag(true);
    w.flag(false);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.flag(false);
    w.bits(0, 2);
    w.se(0);
    w.se(0);
    w.se(0);
    w.flag(true);
    w.flag(false);
    w.flag(false);
    w.flag(true);
    w.flag(true);
    for _ in 0..8 {
        w.flag(false);
    }
    w.se(0);
    let mut configuration = w.nal(0x68);
    configuration.extend(sequence);
    let s = Sps {
        id: 2,
        ..Sps::default()
    };
    let p = Pps {
        id: 1,
        sps: 2,
        cabac: true,
        ..Pps::default()
    };
    let mut current = Slice::idr();
    current.pps = 1;
    let parser = Bitstream::new(Codec::H264, &configuration);
    assert_eq!(
        parser.analyze(&slice(&s, &p, &current)).dependency,
        Dependency::Independent
    );
}
