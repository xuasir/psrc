//! 加密会话协商门控与本地等待，契约见 senkusha.md。
mod support;
use app_core::CancellationToken;
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::*;
use psengine_takion::{launch::*, media::*, protocol::*, wire::*, *};
use std::{
    net::UdpSocket,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;
use zeroize::Zeroizing;

fn options() -> LaunchOptions {
    LaunchOptions {
        version: TakionVersion::Ps5,
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_kbps: 15000,
        mtu_in: 1454,
        mtu_out: 1454,
        rtt: Duration::from_millis(1),
        codec: VideoCodec::H264,
        dualsense: true,
    }
}
fn info(count: usize) -> StreamInfo {
    let mut i = StreamInfo::input_audio();
    i.audio_header[0] = 2;
    i.resolutions = vec![
        Resolution {
            width: 1920,
            height: 1080,
            video_header: vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96]
        };
        count
    ];
    i.start_timeout = Some(0);
    i.afk_timeout = Some(1);
    i.disconnect_timeout = Some(u32::MAX);
    i
}
fn encrypted_host(socket: UdpSocket) -> Host {
    let mut h = Host::accept(socket, false);
    let Message::Big(big) = h.read_message() else {
        panic!()
    };
    let cipher = SessionCipher::new(RegistrationCipherFamily::Ps5, [4; 16], [5; 16]);
    let mut plain = STANDARD.decode(&big.launch_spec).unwrap();
    let mask = cipher.encrypt(0, &vec![0; plain.len()]);
    for (b, k) in plain.iter_mut().zip(mask) {
        *b ^= k;
    }
    assert_eq!(plain.pop(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    let key: [u8; 16] = STANDARD
        .decode(json["handshakeKey"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let mut private = [0; 32];
    private[31] = 2;
    let exchange = MediaKeyExchange::from_private_key(&private).unwrap();
    let offer = exchange.offer(&key);
    let secret = exchange
        .derive_shared(
            big.public_key.as_ref().unwrap(),
            big.signature.as_ref().unwrap(),
            &key,
            PeerKeyAuthentication::VerifyHmac,
        )
        .unwrap();
    h.send_message(Message::Bang(Bang {
        version: 12,
        token: 7,
        key_accepted: true,
        version_accepted: true,
        session: "host-session".into(),
        public_key: Some(offer.public_key.to_vec()),
        signature: Some(offer.authentication.to_vec()),
        version_text: None,
        extended: None,
    }));
    h.security
        .install(
            MediaCipher::new(MediaDirection::HostToClient, &key, &secret),
            MediaCipher::new(MediaDirection::ClientToHost, &key, &secret),
        )
        .unwrap();
    h
}
fn consume_start(h: &mut Host) {
    assert_eq!(h.read_message(), Message::StreamInfoAck);
    assert!(matches!(h.read_message(), Message::Controller(_)));
    assert_eq!(
        h.read_message(),
        Message::StreamInfo(StreamInfo::input_audio())
    );
}
fn start_session(socket: UdpSocket, runtime: MediaRuntimeConfig) -> MediaSession {
    let connection = TakionConnection::connect(
        socket,
        TakionVersion::Ps5,
        config(),
        CancellationToken::default(),
    )
    .unwrap();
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
fn pair() -> (UdpSocket, UdpSocket) {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(host.local_addr().unwrap()).unwrap();
    (host, client)
}
fn assert_no_stream_ack(mut h: Host) {
    h.socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut b = vec![0; 65536];
    while let Ok((n, _)) = h.socket.recv_from(&mut b) {
        if packet_type(&b[..n]).unwrap() == 0 {
            h.handle(&b[..n]);
            while let Some(m) = h.take_message() {
                assert_ne!(m, Message::StreamInfoAck);
            }
        }
    }
}
#[test]
fn worker_rejects_ninth_profile_before_ready_or_stream_ack() {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe_port = probe.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(host);
        h.send_message(Message::StreamInfo(info(9)));
        assert_no_stream_ack(h);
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
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut failed = false;
    while Instant::now() < deadline {
        match engine.poll() {
            Some(MediaEngineEvent::Ready { .. }) => panic!("非法协商发布Ready"),
            Some(MediaEngineEvent::Failed { reason, .. }) => {
                assert!(reason.contains("StreamInfo"));
                failed = true;
                break;
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(failed);
    engine.stop();
    peer.join().unwrap();
}
#[test]
fn encrypted_updates_commit_valid_metadata_and_reject_invalid_without_ack() {
    let (host, client) = pair();
    let (tx, rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(host);
        h.send_message(Message::StreamInfo(info(8)));
        consume_start(&mut h);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut valid = info(8);
        valid.audio_header[0] = 4;
        valid.audio_channels = vec![AudioChannel {
            kind: 900,
            header: valid.audio_header.clone(),
            raw_pcm: Some(true),
        }];
        h.send_message(Message::StreamInfo(valid));
        assert_eq!(h.read_message(), Message::StreamInfoAck);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        h.send_message(Message::StreamInfo(info(9)));
        assert_no_stream_ack(h);
    });
    let mut session = start_session(client, Default::default());
    assert_eq!(session.stream_info(), &info(8));
    tx.send(()).unwrap();
    let MediaEvent::StreamInfo(update) = session
        .next_event(Instant::now() + Duration::from_secs(1))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(update.audio_header[0], 4);
    assert_eq!(session.stream_info(), &update);
    assert_eq!(
        session.audio_negotiation(),
        &update.validate_media().unwrap()
    );
    tx.send(()).unwrap();
    assert!(matches!(
        session.next_event(Instant::now() + Duration::from_secs(1)),
        Err(TakionError::InvalidPacket(_))
    ));
    assert_eq!(session.stream_info(), &update);
    assert_eq!(session.audio_format().channels, 4);
    assert!(matches!(
        session.send_message(1, Message::Heartbeat),
        Err(TakionError::InvalidPhase(_))
    ));
    peer.join().unwrap();
}
#[test]
fn advertised_timeouts_are_preserved_and_local_idle_deadline_remains_effective() {
    let (host, client) = pair();
    let (tx, rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(host);
        h.send_message(Message::StreamInfo(info(1)));
        consume_start(&mut h);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut session = start_session(
        client,
        MediaRuntimeConfig {
            heartbeat: Duration::from_millis(20),
            idle_timeout: Duration::from_millis(80),
            ..Default::default()
        },
    );
    assert_eq!(session.stream_info(), &info(1));
    let now = Instant::now();
    assert!(matches!(
        session.next_event(now + Duration::from_secs(1)),
        Err(TakionError::Timeout("媒体空闲"))
    ));
    assert!(now.elapsed() < Duration::from_secs(1));
    tx.send(()).unwrap();
    peer.join().unwrap();
}
#[test]
fn startup_buffered_stream_update_uses_runtime_validation_and_ack() {
    for count in [8, 9] {
        let (host, client) = pair();
        let peer = std::thread::spawn(move || {
            let mut h = encrypted_host(host);
            h.send_message(Message::StreamInfo(info(1)));
            let mut update = info(count);
            update.audio_header[0] = 4;
            h.send_message(Message::StreamInfo(update));
            consume_start(&mut h);
            if count == 8 {
                assert_eq!(h.read_message(), Message::StreamInfoAck);
            } else {
                assert_no_stream_ack(h);
            }
        });
        let mut session = start_session(client, Default::default());
        let event = session.next_event(Instant::now() + Duration::from_secs(1));
        if count == 8 {
            let MediaEvent::StreamInfo(update) = event.unwrap() else {
                panic!("启动缓冲应交付协商事件");
            };
            assert_eq!(update.resolutions.len(), 8);
            assert_eq!(session.stream_info(), &update);
            assert_eq!(session.audio_format().channels, 4);
        } else {
            assert!(matches!(event, Err(TakionError::InvalidPacket(_))));
            assert_eq!(session.stream_info(), &info(1));
            assert_eq!(session.audio_format().channels, 2);
        }
        peer.join().unwrap();
    }
}
