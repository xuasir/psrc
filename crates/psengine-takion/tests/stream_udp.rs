#[path = "../../psengine-stream/tests/support/h264.rs"]
mod h264;
#[path = "support/media.rs"]
mod media_support;
mod support;
use media_support::*;
use psengine_crypto::RegistrationCipherFamily;
use psengine_stream::{fec, StreamEvent};
use psengine_takion::{device::DeviceFeedback, input::*, media::*, protocol::*, wire::*, *};
use std::{
    net::UdpSocket,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;
use zeroize::Zeroizing;
fn send_device(h: &mut Host) {
    h.send_data(2, 7, &[0, 10, 20, 30]);
}
#[test]
fn real_worker_assembles_fec_and_sends_authenticated_input_microphone_congestion() {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = media.local_addr().unwrap().port();
    let idle_probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe_port = idle_probe.local_addr().unwrap().port();
    let (ready_tx, ready_rx) = mpsc::channel();
    let host = std::thread::spawn(move || {
        let mut h = host_ready(media);
        ready_tx.send(()).unwrap();
        let source = vec![
            vec![0, 2, 0, 0, 1, 0x65, 0, 0],
            vec![0, 3, 0x12, 0x34, 0x56, 0, 0, 0],
        ];
        let parity = fec::encode(&source, 1).unwrap();
        send_video(&mut h, 1, 2, &parity[0]);
        send_video(&mut h, 2, 0, &source[0][..6]);
        send_device(&mut h);
        h.send_av(false, 4, &[8, 9, 10], TakionVersion::Ps5);
        let mut pulse = Vec::new();
        let mut mic_count = 0;
        let mut congestion = false;
        let mut state = false;
        loop {
            let b = h.read_raw();
            match packet_type(&b).unwrap() {
                0 => {
                    h.handle(&b);
                    while let Some(m) = h.take_message() {
                        if matches!(m, Message::Disconnect { .. }) {
                            assert_eq!(pulse, [255, 0]);
                            assert_eq!(mic_count, 3);
                            assert!(congestion && state);
                            return;
                        }
                    }
                }
                1 | 6 => {
                    let opened = h.security.open(&b, Some(12..b.len())).unwrap();
                    h.security.commit(&opened);
                    if packet_type(&b).unwrap() == 6 {
                        InputState::decode(TakionVersion::Ps5, &opened.bytes[12..]).unwrap();
                        state = true;
                    } else {
                        let events = HistoryEvent::decode_all(&opened.bytes[12..]).unwrap();
                        assert_eq!(usize::from(b[3]) + 1, events.len());
                        let HistoryEvent::Button { index: 0, value } = events[0] else {
                            panic!()
                        };
                        let seq = u16::from_be_bytes([b[1], b[2]]) as usize;
                        if seq == pulse.len() {
                            pulse.push(value);
                        } else {
                            assert_eq!(pulse[seq], value);
                        }
                    }
                }
                3 => {
                    let header = AvHeader::parse(TakionVersion::Ps5, &b).unwrap();
                    let opened = h
                        .security
                        .open(&b, Some(header.payload_offset..b.len()))
                        .unwrap();
                    h.security.commit(&opened);
                    assert_eq!(
                        (
                            header.codec,
                            header.audio_source_count,
                            header.audio_fec_count,
                            header.audio_unit_size
                        ),
                        (5, 1, 2, 40)
                    );
                    let payload = &opened.bytes[header.payload_offset..];
                    assert_eq!(usize::from(header.packet_index), mic_count);
                    assert_eq!(&payload[..40], &[mic_count as u8 + 1; 40]);
                    assert_eq!(&payload[40..80], &[1; 40]);
                    assert_eq!(&payload[80..], &[(mic_count as u8).max(1); 40]);
                    mic_count += 1;
                }
                5 => {
                    let opened = h.security.open(&b, None).unwrap();
                    h.security.commit(&opened);
                    let c = Congestion::parse(&opened.bytes).unwrap();
                    if c.received >= 3 {
                        congestion = true;
                    }
                }
                _ => panic!(),
            }
        }
    });
    let mut engine = LanMediaEngine::with_config(MediaNetworkConfig {
        connection: ConnectionConfig {
            handshake_timeout: Duration::from_millis(20),
            handshake_retry: Duration::from_millis(5),
            handshake_attempts: 1,
            ..config()
        },
        probe_port,
        media_port: port,
        ..Default::default()
    });
    engine
        .start(MediaStartRequest {
            host_id: "console".into(),
            peer: "127.0.0.1:9295".parse().unwrap(),
            nonce: [4; 16],
            morning: Zeroizing::new([5; 16]),
            family: RegistrationCipherFamily::Ps5,
            session_id: Zeroizing::new("host-session".into()),
            options: options(),
        })
        .unwrap();
    ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    engine
        .command(MediaCommand::Input(InputState {
            buttons: 1,
            ..Default::default()
        }))
        .unwrap();
    engine
        .command(MediaCommand::Input(InputState::default()))
        .unwrap();
    for v in 1..=3 {
        engine.command(MediaCommand::Microphone([v; 40])).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    let (mut video, mut audio, mut device, mut stats) = (false, false, false, false);
    while Instant::now() < deadline && !(video && audio && device && stats) {
        for e in engine.drain_packets(32) {
            match e {
                MediaEvent::Encoded(StreamEvent::Video(v)) => {
                    assert_eq!(v.data, [0, 0, 1, 0x65, 0x12, 0x34, 0x56]);
                    assert_eq!(v.recovered, 1);
                    video = true;
                }
                MediaEvent::Encoded(StreamEvent::Audio(a)) => {
                    assert_eq!(a.data, [8, 9, 10]);
                    audio = true;
                }
                MediaEvent::Device(DeviceFeedback::Rumble {
                    left: 10,
                    right: 20,
                    ..
                }) => device = true,
                MediaEvent::Network(r) if r.actual.received >= 3 => {
                    assert_eq!(r.actual.recovered, 1);
                    stats = true;
                }
                _ => {}
            }
        }
        if let Some(MediaEngineEvent::Failed { reason, .. }) = engine.poll() {
            panic!("{reason}");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(video && audio && device && stats);
    engine.command(MediaCommand::Disconnect).unwrap();
    host.join().unwrap();
    engine.stop();
    assert!(engine.drain_packets(32).is_empty());
}
#[test]
fn real_worker_delivers_standard_h264_p_b_references_after_authenticated_fec() {
    let s = h264::Sps::default();
    let p = h264::Pps::default();
    let units = [
        h264::Slice::idr(),
        h264::Slice::p(1, 4),
        h264::Slice::b(2, 2),
    ]
    .iter()
    .map(|picture| h264::slice(&s, &p, picture))
    .collect();
    assert_standard_video(
        h264::header(&s, &p),
        units,
        vec![vec![], vec![100], vec![100, 101]],
    );
}
#[test]
fn real_worker_delivers_fmo_complementary_fields_mbaff_and_gap_long_reference() {
    let s = h264::Sps {
        progressive: false,
        mbaff: true,
        gaps: true,
        ..Default::default()
    };
    let p = h264::Pps {
        groups: Some(h264::Groups::Dispersed(2)),
        ..Default::default()
    };
    let mut top = h264::Slice::idr();
    top.field = Some(false);
    top.idr_long = true;
    let mut bottom = top.clone();
    bottom.field = Some(true);
    bottom.poc = 1;
    let mut p_top = h264::Slice::p(1, 2);
    p_top.field = Some(false);
    p_top.lists[0] = vec![(2, 1)];
    let mut p_bottom = h264::Slice::p(1, 3);
    p_bottom.field = Some(true);
    p_bottom.lists[0] = vec![(2, 1)];
    let frame = h264::Slice::p(2, 4);
    let mut gap = h264::Slice::p(4, 8);
    gap.lists[0] = vec![(2, 0)];
    let units = [top, bottom, p_top, p_bottom, frame, gap]
        .into_iter()
        .map(|mut picture| {
            let mut data = h264::slice(&s, &p, &picture);
            picture.first_mb = 1;
            data.extend(h264::slice(&s, &p, &picture));
            data
        })
        .collect();
    assert_standard_video(
        h264::header(&s, &p),
        units,
        vec![
            vec![],
            vec![],
            vec![100],
            vec![101],
            vec![102, 103],
            vec![100, 101],
        ],
    );
}
fn assert_standard_video(video_header: Vec<u8>, units: Vec<Vec<u8>>, expected: Vec<Vec<u16>>) {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = media.local_addr().unwrap().port();
    let idle_probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe_port = idle_probe.local_addr().unwrap().port();
    let encoded = units.clone();
    let (ready_tx, ready_rx) = mpsc::channel();
    let host = std::thread::spawn(move || {
        let mut h = host_ready_with_header(media, video_header);
        ready_tx.send(()).unwrap();
        for (index, unit) in units.iter().enumerate() {
            let size = unit.len().div_ceil(2);
            let source: Vec<_> = unit
                .chunks(size)
                .map(|bytes| {
                    let mut shard = vec![0; size + 2];
                    shard[..2].copy_from_slice(&((size - bytes.len()) as u16).to_be_bytes());
                    shard[2..2 + bytes.len()].copy_from_slice(bytes);
                    shard
                })
                .collect();
            assert_eq!(source.len(), 2);
            let parity = fec::encode(&source, 1).unwrap();
            let frame = 100 + index as u16;
            send_video_frame(&mut h, 1000 + index as u16 * 2, frame, 2, &parity[0]);
            send_video_frame(&mut h, 1001 + index as u16 * 2, frame, 0, &source[0]);
        }
        loop {
            let bytes = h.read_raw();
            if packet_type(&bytes).unwrap() == 0 {
                h.handle(&bytes);
                while let Some(message) = h.take_message() {
                    if matches!(message, Message::Disconnect { .. }) {
                        return;
                    }
                }
            }
        }
    });
    let mut engine = LanMediaEngine::with_config(MediaNetworkConfig {
        connection: ConnectionConfig {
            handshake_timeout: Duration::from_millis(20),
            handshake_retry: Duration::from_millis(5),
            handshake_attempts: 1,
            ..config()
        },
        probe_port,
        media_port: port,
        ..Default::default()
    });
    engine
        .start(MediaStartRequest {
            host_id: "console".into(),
            peer: "127.0.0.1:9295".parse().unwrap(),
            nonce: [4; 16],
            morning: Zeroizing::new([5; 16]),
            family: RegistrationCipherFamily::Ps5,
            session_id: Zeroizing::new("host-session".into()),
            options: options(),
        })
        .unwrap();
    ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut pictures = Vec::new();
    let mut diagnostics = Vec::new();
    while Instant::now() < deadline && pictures.len() < expected.len() {
        for event in engine.drain_packets(32) {
            match event {
                MediaEvent::Encoded(StreamEvent::Video(unit)) => pictures.push(unit),
                MediaEvent::Encoded(event) => diagnostics.push(format!("{event:?}")),
                _ => {}
            }
        }
        if let Some(MediaEngineEvent::Failed { reason, .. }) = engine.poll() {
            panic!("{reason}");
        }
        if pictures.len() < expected.len() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(
        pictures.len(),
        expected.len(),
        "{pictures:?}; {diagnostics:?}"
    );
    for (index, picture) in pictures.iter().enumerate() {
        assert_eq!(picture.data, encoded[index]);
        assert_eq!(picture.recovered, 1);
    }
    for (picture, references) in pictures.iter().zip(expected) {
        assert_eq!(picture.references, references);
    }
    engine.command(MediaCommand::Disconnect).unwrap();
    host.join().unwrap();
    engine.stop();
    assert!(engine.drain_packets(32).is_empty());
}
