#[path = "support/hevc.rs"]
mod hevc;
use hevc::*;
use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    Codec,
};

#[test]
fn fixed_width_nonfirst_addresses_follow_pps_geometry() {
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    assert_eq!(
        parser
            .analyze(&slice(0, 3, false, 1, &[(0, true)], false))
            .dependency,
        Dependency::Previous(1)
    );
}
#[test]
fn explicit_reference_distance_uses_delta_poc_and_sps_sets_resolve() {
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    assert_eq!(
        parser
            .analyze(&slice(0, 3, true, 1, &[(1, true)], false))
            .dependency,
        Dependency::Previous(2)
    );
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[vec![(1, true)]]));
    assert_eq!(
        parser.analyze(&slice(0, 3, true, 1, &[], true)).dependency,
        Dependency::Previous(2)
    );
}
#[test]
fn pps_selects_sps_and_unknown_parameter_identity_keeps_unknown() {
    let mut bytes = sps(0, &[]);
    bytes.extend(pps(3, 0, 1, false));
    let parser = Bitstream::new(Codec::Hevc, &bytes);
    assert_eq!(
        parser
            .analyze(&slice(0, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Unknown
    );
    assert_eq!(
        parser
            .analyze(&slice(3, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Previous(1)
    );
    bytes.extend(pps(4, 7, 1, false));
    let parser = Bitstream::new(Codec::Hevc, &bytes);
    assert_eq!(
        parser
            .analyze(&slice(4, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Unknown
    );
}
#[test]
fn dependent_slices_inherit_only_verified_same_picture_headers() {
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    let mut bytes = slice(0, 3, true, 1, &[(0, true)], false);
    bytes.extend(dependent(0));
    assert_eq!(parser.analyze(&bytes).dependency, Dependency::Previous(1));
    assert_eq!(
        parser.analyze(&dependent(0)).dependency,
        Dependency::Unknown
    );
    let mut bytes = slice(0, 3, true, 1, &[(0, true)], false);
    bytes.extend(dependent(1));
    assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
}

#[test]
fn predicted_sps_sets_and_b_lists_keep_past_and_future_poc_positions() {
    let parser = Bitstream::new(Codec::Hevc, &predicted_header());
    let analysis = parser.analyze(&predicted_b_slice(7));
    assert_eq!(analysis.dependency, Dependency::Previous(1));
    assert_eq!(analysis.reference_deltas(), &[-1, 1]);
    assert_eq!(analysis.picture_order().unwrap().lsb, 7);
}
#[test]
fn active_override_and_list_modification_keep_all_selected_references() {
    let mut bytes = sps(0, &[]);
    bytes.extend(pps(0, 0, 1, true));
    let parser = Bitstream::new(Codec::Hevc, &bytes);
    let analysis = parser.analyze(&modified_slice(false));
    assert_eq!(analysis.dependency, Dependency::Previous(3));
    assert_eq!(analysis.reference_deltas(), &[-3, -1]);
    assert!(parser
        .repair(&modified_slice(false), &analysis, 1)
        .is_none());
    assert_eq!(
        parser.analyze(&modified_slice(true)).dependency,
        Dependency::Unknown
    );
}
#[test]
fn malformed_parameter_sets_and_budget_excess_keep_unknown() {
    for pps_bytes in [vec![0, 0, 1, 68, 1], pps(64, 0, 1, false)] {
        let mut bytes = sps(0, &[]);
        bytes.extend(pps_bytes);
        let parser = Bitstream::new(Codec::Hevc, &bytes);
        assert_eq!(
            parser
                .analyze(&slice(0, 3, true, 1, &[(0, true)], false))
                .dependency,
            Dependency::Unknown
        );
    }
    let parser = Bitstream::new(Codec::Hevc, &header(1, &vec![vec![(0, true)]; 65]));
    assert_eq!(
        parser
            .analyze(&slice(0, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Unknown
    );
}
#[test]
fn repairs_bind_original_headers_and_parameter_generation() {
    let mut parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    let bytes = slice(0, 3, true, 1, &[(1, true)], false);
    let analysis = parser.analyze(&bytes);
    assert!(parser.repair(&bytes, &analysis, 2).is_some());
    assert!(parser.repair(&bytes, &analysis, 1).is_none());
    let mut changed = bytes.clone();
    changed[4] ^= 2;
    assert!(parser.repair(&changed, &analysis, 2).is_none());
    parser.configure(&header(1, &[]));
    assert!(parser.repair(&bytes, &analysis, 2).is_none());
}
#[test]
fn parameter_layers_and_extensions_keep_unknown() {
    let mut layered = sps(0, &[]);
    layered[5] |= 8;
    for mut bytes in [layered, extended_sps()] {
        bytes.extend(pps(0, 0, 1, false));
        let parser = Bitstream::new(Codec::Hevc, &bytes);
        assert_eq!(
            parser
                .analyze(&slice(0, 3, true, 1, &[(0, true)], false))
                .dependency,
            Dependency::Unknown
        );
    }
    let mut bytes = sps(0, &[]);
    bytes.extend(pps_with_extension(0, 0, 1, false, true));
    assert_eq!(
        Bitstream::new(Codec::Hevc, &bytes)
            .analyze(&slice(0, 3, true, 1, &[(0, true)], false))
            .dependency,
        Dependency::Unknown
    );
}
#[test]
fn dependent_segments_require_matching_nal_picture_identity() {
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    for (kind, temporal) in [(0, 1), (1, 2)] {
        let mut next = dependent(0);
        next[4] = kind << 1;
        next[5] = temporal;
        let mut bytes = slice(0, 3, true, 1, &[(0, true)], false);
        bytes.extend(next);
        assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
    }
}
#[test]
fn reserved_vcl_and_inter_irap_keep_unknown() {
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    let mut bytes = slice(0, 3, true, 1, &[(0, true)], false);
    bytes[4] = 10 << 1;
    assert_eq!(parser.analyze(&bytes).dependency, Dependency::Unknown);
    let mut w = Writer::default();
    w.flag(true);
    w.flag(false);
    w.ue(0);
    w.ue(1);
    assert_eq!(parser.analyze(&w.nal(19)).dependency, Dependency::Unknown);
}
#[test]
fn repair_requires_current_semantics_and_every_independent_segment() {
    let bytes = slice(0, 3, true, 1, &[(0, true), (0, false)], false);
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[]));
    let analysis = parser.analyze(&bytes);
    let other = Bitstream::new(Codec::Hevc, &header(2, &[]));
    assert!(other.repair(&bytes, &analysis, 2).is_none());
    let parser = Bitstream::new(Codec::Hevc, &header(1, &[vec![(0, true), (0, false)]]));
    let mut bytes = slice(0, 3, true, 1, &[], true);
    bytes.extend(explicit_with_sets(3, &[(0, true), (0, false)]));
    let analysis = parser.analyze(&bytes);
    assert_eq!(analysis.reference_deltas(), &[-1]);
    assert!(parser.repair(&bytes, &analysis, 2).is_none());
}
