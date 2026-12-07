use psengine_stream::{fec, video::*, *};
use std::time::{Duration, Instant};

// 复用固定 example 的运行向量，补充接收器状态组合。
fn sample(name: &str) -> Vec<u8> {
    let rows: serde_json::Value =
        serde_json::from_str(include_str!("vectors/bitstream.json")).unwrap();
    let hex = rows["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()["data"]
        .as_str()
        .unwrap();
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}
fn config(profile: u8) -> VideoConfig {
    VideoConfig {
        profile,
        codec: Codec::H264,
        width: 1920,
        height: 1080,
        header: sample("h264-sps"),
    }
}
fn receiver() -> VideoReceiver {
    VideoReceiver::new(VideoLimits::default(), vec![config(0), config(1)]).unwrap()
}
fn fragment(frame: u16, profile: u8, data: &[u8]) -> VideoFragment {
    VideoFragment {
        frame,
        unit: 0,
        total: 1,
        fec: 0,
        profile,
        codec: Codec::H264,
        wire_codec: 1,
        data: [vec![0, 0], data.to_vec()].concat(),
    }
}
fn push(r: &mut VideoReceiver, frame: u16, name: &str, now: Instant) -> Vec<StreamEvent> {
    r.push(fragment(frame, 0, &sample(name)), now).unwrap()
}
fn video(events: &[StreamEvent]) -> &EncodedVideo {
    events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Video(unit) => Some(unit),
            _ => None,
        })
        .expect("应交付完整编码单元")
}
fn lost(events: &[StreamEvent], frame: u16) {
    assert!(events.contains(&StreamEvent::VideoLost(LostRange {
        start: frame,
        end: frame,
    })));
    assert!(events
        .iter()
        .all(|event| !matches!(event, StreamEvent::Video(_))));
}
fn shards(data: &[u8]) -> Vec<Vec<u8>> {
    let size = data.len().div_ceil(2);
    data.chunks(size)
        .map(|chunk| {
            let mut shard = ((size - chunk.len()) as u16).to_be_bytes().to_vec();
            shard.extend_from_slice(chunk);
            shard.resize(size + 2, 0);
            shard
        })
        .collect()
}
fn fec_fragment(frame: u16, unit: u16, mut data: Vec<u8>) -> VideoFragment {
    if unit < 2 {
        let padding = u16::from_be_bytes(data[..2].try_into().unwrap()) as usize;
        data.truncate(data.len() - padding);
    }
    VideoFragment {
        total: 3,
        fec: 1,
        unit,
        data,
        ..fragment(frame, 0, &[])
    }
}

#[test]
fn fec_failure_wraps_and_recovers_only_after_valid_idr() {
    let now = Instant::now();
    let mut r = receiver();
    assert!(video(&push(&mut r, 65533, "h264-idr", now)).independent);
    let source = shards(&sample("h264-idr"));
    assert!(r
        .push(fec_fragment(65534, 0, source[0].clone()), now)
        .unwrap()
        .is_empty());
    let later = now + Duration::from_millis(16);
    let events = r.tick(later);
    lost(&events, 65534);
    assert!(events.contains(&StreamEvent::Error(StreamError::Insufficient)));
    assert_eq!(
        events
            .iter()
            .filter(|e| **e == StreamEvent::RequestIdr)
            .count(),
        1
    );
    lost(&push(&mut r, 65535, "h264-p-flags-00", later), 65535);
    let malformed = [0, 0, 0, 1, 0xe5, 0x80];
    lost(&r.push(fragment(0, 0, &malformed), later).unwrap(), 0);
    assert!(video(&push(&mut r, 1, "h264-idr", later)).independent);
    let events = push(&mut r, 2, "h264-p-flags-00", later);
    assert_eq!(video(&events).references, [1]);
    assert_eq!(video(&events).data, sample("h264-p-flags-00"));
    assert!(r.tick(later + Duration::from_secs(1)).is_empty());
    assert_eq!(r.buffered_bytes(), 0);
}

#[test]
fn queued_fragment_burst_completes_before_idle_expiration() {
    let now = Instant::now();
    let data = sample("h264-idr");
    let mut r = VideoReceiver::new(
        VideoLimits {
            wait: Duration::from_millis(50),
            ..Default::default()
        },
        vec![config(0)],
    )
    .unwrap();
    let size = data.len().div_ceil(3);
    let chunks: Vec<_> = data.chunks(size).collect();
    assert_eq!(chunks.len(), 3);
    let mut events = Vec::new();
    for (unit, chunk) in chunks.iter().enumerate() {
        let padding = size - chunk.len();
        let packet = VideoFragment {
            total: 3,
            unit: unit as u16,
            data: [(padding as u16).to_be_bytes().as_slice(), chunk].concat(),
            ..fragment(40, 0, &[])
        };
        events.extend(
            r.push(packet, now + Duration::from_millis([0, 60, 61][unit]))
                .unwrap(),
        );
    }
    assert_eq!(video(&events).data, data);
    assert!(events
        .iter()
        .all(|e| !matches!(e, StreamEvent::VideoLost(_))));
    assert_eq!(r.buffered_bytes(), 0);
}

#[test]
fn idr_retries_use_exact_deadlines_then_continue_at_a_bounded_rate() {
    let now = Instant::now();
    let limits = VideoLimits {
        idr_attempts: 3,
        ..Default::default()
    };
    let mut r = VideoReceiver::new(limits, vec![config(0)]).unwrap();
    push(&mut r, 10, "h264-idr", now);
    assert!(r
        .decoder_rejected(10, now)
        .contains(&StreamEvent::RequestIdr));
    assert!(r.tick(now + Duration::from_millis(199)).is_empty());
    assert_eq!(
        r.tick(now + Duration::from_millis(200)),
        [StreamEvent::RequestIdr]
    );
    assert_eq!(
        r.tick(now + Duration::from_millis(400)),
        [StreamEvent::RequestIdr]
    );
    let events = r.decoder_rejected(10, now + Duration::from_millis(600));
    assert_eq!(
        events,
        [StreamEvent::VideoLost(LostRange { start: 10, end: 10 })]
    );
    assert!(r.tick(now + Duration::from_millis(1399)).is_empty());
    assert_eq!(
        r.tick(now + Duration::from_millis(1400)),
        [StreamEvent::RequestIdr]
    );
    assert!(r.tick(now + Duration::from_millis(2399)).is_empty());
    assert_eq!(
        r.tick(now + Duration::from_millis(2400)),
        [StreamEvent::RequestIdr]
    );
    let later = now + Duration::from_secs(31);
    assert!(video(&push(&mut r, 11, "h264-idr", later)).independent);
    assert!(r
        .decoder_rejected(11, later)
        .contains(&StreamEvent::RequestIdr));
}

#[test]
fn optional_fec_idr_keeps_mandatory_decoder_recovery() {
    let now = Instant::now();
    let mut r = VideoReceiver::new(
        VideoLimits {
            request_idr_on_fec_failure: false,
            ..Default::default()
        },
        vec![config(0)],
    )
    .unwrap();
    push(&mut r, 10, "h264-idr", now);
    let source = shards(&sample("h264-idr"));
    r.push(fec_fragment(11, 0, source[0].clone()), now).unwrap();
    let events = r.tick(now + Duration::from_millis(20));
    lost(&events, 11);
    assert!(!events.contains(&StreamEvent::RequestIdr));
    assert!(r
        .decoder_rejected(11, now + Duration::from_millis(25))
        .contains(&StreamEvent::RequestIdr));
    push(&mut r, 12, "h264-idr", now + Duration::from_millis(30));
    assert!(r.tick(now + Duration::from_secs(1)).is_empty());
}

#[test]
fn duplicate_parity_keeps_the_first_deadline_and_fec_success_preserves_bytes() {
    let now = Instant::now();
    let mut r = receiver();
    let data = sample("h264-idr");
    let source = shards(&data);
    let parity = fec::encode(&source, 1).unwrap();
    assert!(r
        .push(fec_fragment(10, 2, parity[0].clone()), now)
        .unwrap()
        .is_empty());
    assert!(r
        .push(
            fec_fragment(10, 2, parity[0].clone()),
            now + Duration::from_millis(5)
        )
        .unwrap()
        .is_empty());
    let last = now + Duration::from_millis(10);
    let events = r
        .push(fec_fragment(10, 0, source[0].clone()), last)
        .unwrap();
    let unit = video(&events);
    assert_eq!(unit.data, data);
    assert_eq!((unit.recovered, unit.network_missing), (1, 1));
    assert_eq!((unit.first_receive, unit.last_receive), (now, last));
    assert!(events
        .iter()
        .all(|e| !matches!(e, StreamEvent::RequestIdr | StreamEvent::VideoLost(_))));
    assert!(r
        .push(fec_fragment(10, 1, source[1].clone()), last)
        .unwrap()
        .is_empty());
    assert_eq!(r.buffered_bytes(), 0);
}

#[test]
fn invalid_padding_releases_the_frame_and_next_idr_resets_recovery() {
    let now = Instant::now();
    let mut r = receiver();
    let mut f = fragment(10, 0, &sample("h264-idr"));
    f.data[1] = 1;
    f.data.push(7);
    // FEC 片提供相同码字长度，保留源片尾部的非零 padding。
    f.total = 2;
    f.fec = 1;
    let parity = fec::encode(&[f.data.clone()], 1).unwrap();
    let mut p = f.clone();
    p.unit = 1;
    p.data = parity[0].clone();
    let events = r.push(p, now).unwrap();
    lost(&events, 10);
    assert!(events.contains(&StreamEvent::Error(StreamError::Invalid("视频 padding"))));
    assert_eq!(r.buffered_bytes(), 0);
    assert!(video(&push(&mut r, 11, "h264-idr", now)).independent);
    assert_eq!(
        video(&push(&mut r, 12, "h264-p-flags-00", now)).references,
        [11]
    );
}

#[test]
fn profile_switch_emits_configuration_and_requires_a_new_independent_chain() {
    let now = Instant::now();
    let mut r = receiver();
    push(&mut r, 10, "h264-idr", now);
    let events = r
        .push(fragment(11, 1, &sample("h264-p-flags-00")), now)
        .unwrap();
    lost(&events, 11);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, StreamEvent::VideoConfig(_)))
            .count(),
        1
    );
    assert!(events.contains(&StreamEvent::VideoConfig(config(1))));
    let events = r.push(fragment(12, 1, &sample("h264-idr")), now).unwrap();
    assert_eq!(video(&events).profile, 1);
    assert!(video(&events).independent);
    assert!(events
        .iter()
        .all(|e| !matches!(e, StreamEvent::VideoConfig(_))));
    let events = r
        .push(fragment(13, 1, &sample("h264-p-flags-00")), now)
        .unwrap();
    assert_eq!(video(&events).references, [12]);
    assert!(r.tick(now + Duration::from_secs(1)).is_empty());
}

#[test]
fn decoder_rejection_removes_current_and_later_references() {
    let now = Instant::now();
    let mut r = receiver();
    push(&mut r, 10, "h264-idr", now);
    assert_eq!(
        video(&push(&mut r, 11, "h264-p-flags-00", now)).references,
        [10]
    );
    assert_eq!(
        video(&push(&mut r, 12, "h264-p-flags-00", now)).references,
        [11]
    );
    lost(&r.decoder_rejected(11, now), 11);
    lost(&push(&mut r, 13, "h264-p-flags-00", now), 13);
    push(&mut r, 14, "h264-idr", now);
    assert_eq!(
        video(&push(&mut r, 15, "h264-p-flags-00", now)).references,
        [14]
    );
}

#[test]
fn rejected_configuration_preserves_buffered_fragments_and_active_parser() {
    let now = Instant::now();
    let mut r = receiver();
    let source = shards(&sample("h264-idr"));
    r.push(fec_fragment(10, 0, source[0].clone()), now).unwrap();
    let before = r.buffered_bytes();
    assert_eq!(r.configure(vec![]), Err(StreamError::Invalid("视频配置")));
    assert_eq!(r.buffered_bytes(), before);
    assert!(video(&r.push(fec_fragment(10, 1, source[1].clone()), now).unwrap()).independent);
    assert_eq!(
        video(&push(&mut r, 11, "h264-p-flags-00", now)).references,
        [10]
    );
    assert_eq!(r.buffered_bytes(), 0);
}
