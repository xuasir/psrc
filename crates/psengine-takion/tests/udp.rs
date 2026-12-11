mod support;
use app_core::CancellationToken;
use psengine_crypto::{
    MediaCipher, MediaDirection, MediaKeyExchange, PeerKeyAuthentication, RegistrationCipherFamily,
    SessionCipher,
};
use psengine_takion::{launch::*, media::*, protocol::*, senkusha::*, wire::*, *};
use std::{
    net::UdpSocket,
    time::{Duration, Instant},
};
use support::*;
fn pair() -> (UdpSocket, UdpSocket) {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(host.local_addr().unwrap()).unwrap();
    (host, client)
}
#[test]
fn failed_probe_has_explicit_fallback_parameters() {
    let (_host, client) = pair();
    let result = probe(
        client,
        ConnectionConfig {
            handshake_retry: Duration::from_millis(5),
            handshake_timeout: Duration::from_millis(10),
            handshake_attempts: 1,
            ..config()
        },
        ProbeConfig::default(),
        CancellationToken::default(),
    )
    .unwrap();
    assert!(matches!(result.status, ProbeStatus::Fallback { .. }));
    assert_eq!(
        (result.mtu_in, result.mtu_out, result.samples),
        (1454, 1454, 0)
    );
    assert_eq!(result.rtt, Duration::from_micros(1000));
    assert!(!result.df_enabled);
}
#[test]
fn udp_retries_handshake_and_uses_remote_tag_sequence() {
    let (host, client) = pair();
    let worker = std::thread::spawn(move || {
        let mut h = Host::accept(host, true);
        assert_eq!(h.read_message(), Message::Heartbeat);
        h.send_message(Message::Disconnect {
            reason: "done".into(),
            extended: None,
        });
    });
    let mut c = TakionConnection::connect_with_tag(
        client,
        TakionVersion::Probe,
        config(),
        CancellationToken::default(),
        0x11223344,
    )
    .unwrap();
    assert_ne!(
        c.peer_parameters().initial_sequence,
        c.peer_parameters().tag
    );
    c.send_data(1, 0, &Message::Heartbeat.encode().unwrap())
        .unwrap();
    loop {
        if let TransportEvent::Data(d) = c
            .next_event(Instant::now() + Duration::from_secs(1))
            .unwrap()
        {
            assert!(matches!(
                Message::decode(&d.payload).unwrap(),
                Message::Disconnect { .. }
            ));
            break;
        }
    }
    worker.join().unwrap();
}
#[test]
fn encrypted_media_start_early_av_negotiation_heartbeat_and_disconnect() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (host, client) = pair();
    let worker = std::thread::spawn(move || {
        let mut h = Host::accept(host, false);
        let Message::Big(big) = h.read_message() else {
            panic!()
        };
        assert_eq!(big.version, 12);
        assert_eq!(big.session, "host-session");
        assert_eq!(big.encrypted_key, [0; 4]);
        let cipher = SessionCipher::new(RegistrationCipherFamily::Ps5, [4; 16], [5; 16]);
        let mut plain = STANDARD.decode(&big.launch_spec).unwrap();
        let zero = cipher.encrypt(0, &vec![0; plain.len()]);
        for (b, k) in plain.iter_mut().zip(zero) {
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
        h.send_av(false, 1, &[8, 9, 10], TakionVersion::Ps5);
        let mut info = StreamInfo::input_audio();
        info.audio_header[0] = 2;
        info.resolutions = vec![Resolution {
            width: 1920,
            height: 1080,
            video_header: vec![0, 0, 0, 1, 103],
        }];
        h.send_message(Message::StreamInfo(info));
        assert_eq!(h.read_message(), Message::StreamInfoAck);
        assert!(matches!(
            h.read_message(),
            Message::Controller(ControllerConnection {
                connected: Some(true),
                kind: Some(6),
                ..
            })
        ));
        assert_eq!(
            h.read_message(),
            Message::StreamInfo(StreamInfo::input_audio())
        );
        assert_eq!(h.read_message(), Message::IdrRequest);
        let history = [0x80, 0x88, 0, 0x80, 0x88, 0xff];
        for (seq, count_field) in [(4, 0), (5, 1)] {
            let pos = h.security.reserve(history.len() + 16).unwrap();
            let mut packet = feedback_packet(false, seq, pos, &history).unwrap();
            packet[3] = count_field;
            let end = packet.len();
            h.security.seal(&mut packet, pos, Some(12..end)).unwrap();
            h.socket.send_to(&packet, h.peer).unwrap();
        }
        assert_eq!(h.read_message(), Message::Heartbeat);
        h.send_message(Message::Disconnect {
            reason: "Host complete".into(),
            extended: None,
        });
    });
    let connection = TakionConnection::connect(
        client,
        TakionVersion::Ps5,
        config(),
        CancellationToken::default(),
    )
    .unwrap();
    let options = LaunchOptions {
        version: TakionVersion::Ps5,
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_kbps: 15000,
        mtu_in: 1454,
        mtu_out: 1454,
        rtt: Duration::from_millis(3),
        codec: VideoCodec::H264,
        dualsense: true,
    };
    let cipher = SessionCipher::new(RegistrationCipherFamily::Ps5, [4; 16], [5; 16]);
    let mut session = MediaSession::start(
        connection,
        &options,
        "host-session",
        &cipher,
        PeerKeyAuthentication::VerifyHmac,
        MediaRuntimeConfig {
            heartbeat: Duration::from_millis(20),
            ..Default::default()
        },
        Instant::now() + Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(session.audio_format().channels, 2);
    let MediaEvent::Av(av) = session
        .next_event(Instant::now() + Duration::from_secs(1))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(av.payload, [8, 9, 10]);
    session.request_idr().unwrap();
    let MediaEvent::Feedback(history) = session
        .next_event(Instant::now() + Duration::from_secs(1))
        .unwrap()
    else {
        panic!("等待数量与明文匹配的输入历史")
    };
    assert_eq!(history.sequence, 5);
    assert_eq!(history.payload, [0x80, 0x88, 0, 0x80, 0x88, 255]);
    assert!(
        matches!(session.next_event(Instant::now()+Duration::from_secs(1)).unwrap(),MediaEvent::Disconnected(reason)if reason=="Host complete")
    );
    worker.join().unwrap();
}
#[test]
fn probe_measures_rtt_and_both_mtu_directions() {
    let (host, client) = pair();
    let worker = std::thread::spawn(move || {
        let mut h = Host::accept(host, false);
        assert_eq!(h.read_message(), Message::ProtocolRequest(vec![9]));
        h.send_message(Message::ProtocolAck(Some(9)));
        assert!(matches!(
            h.read_message(),
            Message::Big(Big { version: 9, .. })
        ));
        h.send_message(Message::Bang(Bang {
            version: 9,
            token: 0,
            key_accepted: true,
            version_accepted: true,
            session: String::new(),
            public_key: None,
            signature: None,
            version_text: None,
            extended: None,
        }));
        loop {
            let b = h.read_raw();
            if packet_type(&b).unwrap() == 3 {
                let header = AvHeader::parse(TakionVersion::Probe, &b).unwrap();
                if header.frame_index == 1 || b.len() + 28 <= 620 {
                    h.socket.send_to(&b, h.peer).unwrap();
                }
                continue;
            }
            h.handle(&b);
            while let Some(m) = h.take_message() {
                match m {
                    Message::Senkusha(SenkushaCommand::Mtu(m)) => {
                        if m.requested <= 640 {
                            h.send_av(
                                true,
                                m.id as u16,
                                &vec![0; m.requested as usize - 28 - 21],
                                TakionVersion::Probe,
                            );
                        }
                    }
                    Message::Senkusha(SenkushaCommand::ClientMtu(m)) => {
                        if m.enabled {
                            h.send_message(Message::Senkusha(SenkushaCommand::ClientMtu(m)));
                        } else {
                            assert_eq!(m.requested, 620);
                        }
                    }
                    Message::Disconnect { .. } => return,
                    _ => {}
                }
            }
        }
    });
    let mut connection = TakionConnection::connect(
        client,
        TakionVersion::Probe,
        config(),
        CancellationToken::default(),
    )
    .unwrap();
    let result = probe_connected(
        &mut connection,
        &ProbeConfig {
            min_mtu: 576,
            max_mtu: 700,
            ping_count: 2,
            candidate_attempts: 1,
            total_timeout: Duration::from_secs(3),
            phase_timeout: Duration::from_millis(500),
            fallback: false,
        },
    )
    .unwrap();
    assert_eq!(result.mtu_in, 640);
    assert_eq!(result.mtu_out, 620);
    assert_eq!(result.samples, 2);
    assert_eq!(result.status, ProbeStatus::Measured);
    worker.join().unwrap();
}
#[test]
fn cancelled_handshake_and_background_start_release_promptly() {
    let (_, client) = pair();
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    assert!(matches!(
        TakionConnection::connect(client, TakionVersion::Probe, config(), cancelled),
        Err(TakionError::Cancelled)
    ));
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut engine = LanMediaEngine::with_config(MediaNetworkConfig {
        probe_port: peer.local_addr().unwrap().port(),
        connection: config(),
        ..Default::default()
    });
    engine
        .start(MediaStartRequest {
            host_id: "cancel".into(),
            peer: peer.local_addr().unwrap(),
            nonce: [0; 16],
            morning: zeroize::Zeroizing::new([1; 16]),
            family: RegistrationCipherFamily::Ps5,
            session_id: zeroize::Zeroizing::new("session".into()),
            options: LaunchOptions {
                version: TakionVersion::Ps5,
                width: 1280,
                height: 720,
                fps: 60,
                bitrate_kbps: 10000,
                mtu_in: 1454,
                mtu_out: 1454,
                rtt: Duration::ZERO,
                codec: VideoCodec::H264,
                dualsense: true,
            },
        })
        .unwrap();
    let started = Instant::now();
    engine.stop();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(engine.poll().is_none());
}
