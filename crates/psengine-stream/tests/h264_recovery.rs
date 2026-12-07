#[path = "support/h264.rs"]
mod h264;
use h264::*;
use psengine_stream::{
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
fn recovery_intra_forgets_unavailable_old_pictures_and_preserves_new_references() {
    let s = Sps::default();
    let p = Pps::default();
    let mut r = receiver(&s, &p);
    push(&mut r, 90, slice(&s, &p, &Slice::idr()));
    r.decoder_rejected(90, Instant::now());
    let mut intra = Slice::intra(7, 14);
    // 主机 DPB 仍有旧图片，恢复 I 图片只清除其旧引用。
    intra.mmco = Some(vec![(1, 0, 0)]);
    let bytes = slice(&s, &p, &intra);
    let events = push(&mut r, 91, bytes.clone());
    assert!(events
        .iter()
        .any(|e| matches!(e, StreamEvent::Video(v) if v.independent && v.data == bytes)));
    assert_eq!(
        refs(&push(&mut r, 92, slice(&s, &p, &Slice::p(8, 0)))),
        [91]
    );
    // 后续 P 图片请求恢复前已失效的引用，继续走损坏恢复。
    let mut old = Slice::p(9, 2);
    old.lists[0] = vec![(0, 2)];
    assert!(push(&mut r, 93, slice(&s, &p, &old))
        .iter()
        .any(|e| matches!(e, StreamEvent::VideoLost(_))));
}
