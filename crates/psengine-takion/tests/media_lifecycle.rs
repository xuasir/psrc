#[path = "support/media.rs"]
mod media_support;
mod support;
use app_core::CancellationToken;
use media_support::*;
use psengine_crypto::{PeerKeyAuthentication, RegistrationCipherFamily, SessionCipher};
use psengine_takion::{media::*, protocol::*, wire::*, *};
use std::{
    net::UdpSocket,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;
use zeroize::Zeroizing;

fn info() -> StreamInfo {
    let mut info = StreamInfo::input_audio();
    info.resolutions = vec![Resolution {
        width: 1920,
        height: 1080,
        video_header: vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96],
    }];
    info
}
fn start_session(
    socket: UdpSocket,
    cancel: CancellationToken,
    runtime: MediaRuntimeConfig,
) -> MediaSession {
    let connection =
        TakionConnection::connect(socket, TakionVersion::Ps5, config(), cancel).unwrap();
    MediaSession::start(
        connection,
        &options(),
        "host-session",
        &SessionCipher::new(RegistrationCipherFamily::Ps5, [4; 16], [5; 16]),
        PeerKeyAuthentication::VerifyHmac,
        runtime,
        Instant::now() + Duration::from_secs(2),
    )
    .unwrap()
}
fn consume_start(h: &mut Host) {
    assert_eq!(h.read_message(), Message::StreamInfoAck);
    assert!(matches!(h.read_message(), Message::Controller(_)));
    assert!(matches!(h.read_message(), Message::StreamInfo(_)));
}

#[test]
fn cancellation_precedes_delivery_of_startup_buffered_media() {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(host.local_addr().unwrap()).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(host);
        // AV 在 StreamInfo 之前送达，保证进入启动缓存。
        h.send_av(false, 10, &[1, 2, 3], TakionVersion::Ps5);
        h.send_message(Message::StreamInfo(info()));
        consume_start(&mut h);
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let cancel = CancellationToken::default();
    let mut session = start_session(client, cancel.clone(), Default::default());
    cancel.cancel();
    let result = session.next_event(Instant::now() + Duration::from_secs(1));
    let released = session.connection().socket().is_err();
    done_tx.send(()).unwrap();
    peer.join().unwrap();
    assert!(matches!(result, Err(TakionError::Cancelled)), "{result:?}");
    assert!(released);
    assert!(matches!(
        session.next_event(Instant::now()),
        Err(TakionError::InvalidPhase(_))
    ));
}

#[test]
fn idle_deadline_precedes_delivery_of_startup_buffered_media() {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(host.local_addr().unwrap()).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(host);
        h.send_av(false, 10, &[1, 2, 3], TakionVersion::Ps5);
        h.send_message(Message::StreamInfo(info()));
        consume_start(&mut h);
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut session = start_session(
        client,
        Default::default(),
        MediaRuntimeConfig {
            heartbeat: Duration::from_millis(10),
            idle_timeout: Duration::from_millis(20),
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_millis(30));
    let result = session.next_event(Instant::now() + Duration::from_secs(1));
    let released = session.connection().socket().is_err();
    done_tx.send(()).unwrap();
    peer.join().unwrap();
    assert!(
        matches!(result, Err(TakionError::Timeout("媒体空闲"))),
        "{result:?}"
    );
    assert!(released);
}

fn request() -> MediaStartRequest {
    MediaStartRequest {
        host_id: "console".into(),
        peer: "127.0.0.1:9295".parse().unwrap(),
        nonce: [4; 16],
        morning: Zeroizing::new([5; 16]),
        family: RegistrationCipherFamily::Ps5,
        session_id: Zeroizing::new("host-session".into()),
        options: options(),
    }
}
fn network(probe: &UdpSocket, media: &UdpSocket) -> MediaNetworkConfig {
    MediaNetworkConfig {
        probe_port: probe.local_addr().unwrap().port(),
        media_port: media.local_addr().unwrap().port(),
        connection: ConnectionConfig {
            handshake_timeout: Duration::from_millis(20),
            handshake_retry: Duration::from_millis(5),
            handshake_attempts: 1,
            ..config()
        },
        ..Default::default()
    }
}
fn await_terminal(engine: &mut LanMediaEngine) -> MediaEngineEvent {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if let Some(event @ (MediaEngineEvent::Stopped { .. } | MediaEngineEvent::Failed { .. })) =
            engine.poll()
        {
            return event;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("媒体 worker 应在有界等待后结束");
}

#[test]
fn requested_disconnect_without_ack_finishes_as_a_local_stop() {
    requested_disconnect(false);
}
#[test]
fn requested_disconnect_with_exhausted_retries_finishes_as_a_local_stop() {
    requested_disconnect(true);
}
fn requested_disconnect(exhaust_retries: bool) {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut c = network(&probe, &media);
    if exhaust_retries {
        c.connection.reliability.retransmit_interval = Duration::from_millis(20);
        c.connection.reliability.retransmit_limit = 1;
    }
    let mut engine = LanMediaEngine::with_config(c);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = host_ready(media);
        ready_tx.send(()).unwrap();
        // 验证真实认证后的 Disconnect，保留 ACK 缺失以触发确认期限。
        loop {
            let bytes = h.read_raw();
            if packet_type(&bytes).unwrap() != 0 {
                continue;
            }
            let packet = ControlPacket::parse(&bytes).unwrap();
            if packet.chunk != Chunk::Data {
                h.handle(&bytes);
                continue;
            }
            let opened = h.security.open(&bytes, None).unwrap();
            let fragment = DataFragment::parse(packet.flags, &opened.bytes[17..]).unwrap();
            if matches!(
                Message::decode(&fragment.body[1..]),
                Ok(Message::Disconnect { .. })
            ) {
                assert_eq!(fragment.channel, 1);
                h.security.commit(&opened);
                break;
            }
            h.handle(&bytes);
        }
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    engine.start(request()).unwrap();
    ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    engine.command(MediaCommand::Disconnect).unwrap();
    let event = await_terminal(&mut engine);
    done_tx.send(()).unwrap();
    peer.join().unwrap();
    engine.stop();
    assert!(
        matches!(event, MediaEngineEvent::Stopped { ref reason, .. } if reason.contains("确认超时")),
        "{event:?}"
    );
}

fn terminal_discards_media(idle: bool) {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut c = network(&probe, &media);
    if idle {
        c.runtime.heartbeat = Duration::from_millis(20);
        c.runtime.idle_timeout = Duration::from_millis(80);
    }
    let mut engine = LanMediaEngine::with_config(c);
    let (done_tx, done_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = host_ready(media);
        send_video(&mut h, 1, 0, &[0, 0, 0, 0, 1, 0x65, 0x80]);
        send_video(&mut h, 2, 1, &[0, 0, 0x12, 0x34, 0x56, 0x78, 0x80]);
        h.send_av(false, 10, &[1, 2, 3], TakionVersion::Ps5);
        h.send_data(2, 7, &[0, 10, 20, 30]);
        // 首次拥塞报告证明管线已接收 AV；主线程保留输出直到终结。
        loop {
            let bytes = h.read_raw();
            match packet_type(&bytes).unwrap() {
                0 => h.handle(&bytes),
                5 => {
                    let opened = h.security.open(&bytes, None).unwrap();
                    let report = Congestion::parse(&opened.bytes).unwrap();
                    h.security.commit(&opened);
                    if report.received >= 3 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if !idle {
            h.send_message(Message::Disconnect {
                reason: "host ended".into(),
                extended: None,
            });
        }
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    engine.start(request()).unwrap();
    let event = await_terminal(&mut engine);
    let output = engine.drain_packets(64);
    done_tx.send(()).unwrap();
    peer.join().unwrap();
    let drops = engine.dropped_packets();
    engine.stop();
    if idle {
        assert!(
            matches!(event, MediaEngineEvent::Failed { ref reason, .. } if reason.contains("媒体空闲")),
            "{event:?}"
        );
    } else {
        assert!(
            matches!(event, MediaEngineEvent::Stopped { ref reason, .. } if reason == "host ended"),
            "{event:?}"
        );
    }
    assert!(
        output.iter().all(|event| !matches!(
            event,
            MediaEvent::Av(_)
                | MediaEvent::Encoded(StreamEvent::Video(_) | StreamEvent::Audio(_))
                | MediaEvent::Feedback(_)
                | MediaEvent::Device(_)
        )),
        "{output:?}"
    );
    assert!(output
        .iter()
        .any(|event| matches!(event, MediaEvent::Network(_))));
    assert!(drops >= 3);
}
#[test]
fn remote_disconnect_discards_queued_video_audio_and_device_feedback() {
    terminal_discards_media(false);
}
#[test]
fn idle_failure_discards_queued_video_audio_and_device_feedback() {
    terminal_discards_media(true);
}
