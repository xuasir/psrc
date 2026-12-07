//! 损坏NAL恢复点与配置不变量，依据 video.md。
use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    Codec,
};
#[test]
fn truncated_or_forbidden_recovery_nals_keep_unknown_dependency() {
    let h264 = Bitstream::new(Codec::H264, &[]);
    for bytes in [&[0, 0, 0, 1, 0x65][..], &[0, 0, 0, 1, 0xe5, 0x80][..]] {
        assert_eq!(h264.analyze(bytes).dependency, Dependency::Unknown);
    }
    let hevc = Bitstream::new(Codec::Hevc, &[]);
    for bytes in [
        &[0, 0, 0, 1, 0x28, 1][..],
        &[0, 0, 0, 1, 0xa8, 1, 0x80][..],
        &[0, 0, 0, 1, 0x28, 0, 0x80][..],
    ] {
        assert_eq!(hevc.analyze(bytes).dependency, Dependency::Unknown);
    }
    assert_eq!(
        h264.analyze(&[0, 0, 0, 1, 0x65, 0x80]).dependency,
        Dependency::Independent
    );
    assert_eq!(
        hevc.analyze(&[0, 0, 0, 1, 0x28, 1, 0x80]).dependency,
        Dependency::Independent
    );
}
#[test]
fn forbidden_sps_clears_configuration_and_keeps_slice_unknown() {
    let mut p = Bitstream::new(Codec::H264, &[0, 0, 0, 1, 0x67, 66, 0, 30, 0x96]);
    assert!(p.frame_bits().is_some());
    p.configure(&[0, 0, 0, 1, 0xe7, 66, 0, 30, 0x96]);
    assert_eq!(p.frame_bits(), None);
}
