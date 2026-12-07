use psengine_crypto::*;
use psengine_registry::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

fn profile_name(profile: RegistrationProtocolProfile) -> &'static str {
    match profile {
        RegistrationProtocolProfile::Ps4V8 => "ps4V8",
        RegistrationProtocolProfile::Ps4V9 => "ps4V9",
        RegistrationProtocolProfile::Ps4V10 => "ps4V10",
        RegistrationProtocolProfile::Ps5V1 => "ps5V1",
    }
}
fn family(profile: RegistrationProtocolProfile) -> RegistrationCipherFamily {
    match profile {
        RegistrationProtocolProfile::Ps4V8 | RegistrationProtocolProfile::Ps4V9 => {
            RegistrationCipherFamily::Ps4Legacy
        }
        RegistrationProtocolProfile::Ps4V10 => RegistrationCipherFamily::Ps4Modern,
        RegistrationProtocolProfile::Ps5V1 => RegistrationCipherFamily::Ps5,
    }
}
fn decode(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
fn draft(profile: RegistrationProtocolProfile, port: u16) -> RegistrationRequestDraft {
    RegistrationRequestDraft {
        host_id: "console".into(),
        host_name: "Console".into(),
        address: "127.0.0.1".into(),
        platform: profile.platform(),
        profile,
        registration_port: port,
        session_port: 9295,
        mode: RegistrationMode::LanPin,
        account_kind: RegistrationAccountKind::AccountId,
        psn_online_id: None,
        psn_account_id: None,
        local_address: None,
    }
}
fn engine(
    profile: RegistrationProtocolProfile,
    port: u16,
    timeout: Duration,
) -> Arc<StatefulRegistrationEngine> {
    let engine = Arc::new(StatefulRegistrationEngine::new_with_dependencies(
        Box::new(RpRegistrationCryptoProvider::default()),
        Box::new(TcpLanRegistrationTransport {
            config: RegistrationNetworkConfig {
                total_timeout: timeout,
                search_timeout: timeout,
                settle_delay: Duration::from_millis(1),
            },
        }),
    ));
    engine
        .execute(RegistrationCommand::Prepare {
            draft: draft(profile, port),
        })
        .unwrap();
    engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".into(),
        })
        .unwrap();
    engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "AQIDBAUGBwg=".into(),
        })
        .unwrap();
    engine
}
fn sockets() -> (TcpListener, UdpSocket, u16) {
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    tcp.set_nonblocking(true).unwrap();
    let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    (tcp, udp, port)
}
fn receive(
    tcp: TcpListener,
    udp: UdpSocket,
    profile: RegistrationProtocolProfile,
) -> (TcpStream, RegistrationCipher) {
    let mut buf = [0; 2048];
    let (n, source) = udp.recv_from(&mut buf).unwrap();
    let ps5 = profile == RegistrationProtocolProfile::Ps5V1;
    assert_eq!(&buf[..n], if ps5 { b"SRC3\0" } else { b"SRC2\0" });
    udp.send_to(if ps5 { b"RES3\0" } else { b"RES2\0" }, source)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut stream = loop {
        match tcp.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(e) => panic!("accept: {e}"),
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut request = Vec::new();
    let (end, len) = loop {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0);
        request.extend_from_slice(&buf[..n]);
        if let Some(end) = request
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|i| i + 4)
        {
            let text = std::str::from_utf8(&request[..end]).unwrap();
            assert!(text.starts_with(&format!(
                "POST {} HTTP/1.1\r\n HTTP/1.1\r\n",
                profile.request_path()
            )));
            assert!(text.contains("HOST: 127.0.0.1\r\n"));
            match profile.rp_version() {
                Some(v) => assert!(text.contains(&format!("RP-Version: {v}\r\n"))),
                None => assert!(!text.contains("RP-Version:")),
            };
            let len = text
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            break (end, len);
        }
    };
    while request.len() < end + len {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0);
        request.extend_from_slice(&buf[..n]);
    }
    let payload = &request[end..end + len];
    assert!(payload.len() > 480);
    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
        "../../psengine-crypto/tests/vectors/registration.json"
    ))
    .unwrap();
    let zero = decode(
        fixtures["facts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["profile"] == profile_name(profile))
            .unwrap()["zeroAeropause"]
            .as_str()
            .unwrap(),
    );
    let mut token = [0; 16];
    if family(profile) == RegistrationCipherFamily::Ps4Legacy {
        token.copy_from_slice(&payload[0x11c..0x12c]);
    } else {
        token[..8].copy_from_slice(&payload[0x191..0x199]);
        token[8..].copy_from_slice(&payload[0xc7..0xcf]);
    }
    let mut seed = [0; 16];
    for i in 0..16 {
        let bias = if ps5 {
            (i as u8).wrapping_sub(0x2d)
        } else {
            (i as u8).wrapping_add(0x29)
        };
        seed[i] = if family(profile) == RegistrationCipherFamily::Ps4Legacy {
            (token[i] ^ (zero[i] ^ 0_u8.wrapping_sub(bias))).wrapping_add(bias)
        } else {
            token[i].wrapping_sub(bias) ^ zero[i].wrapping_sub(bias)
        };
    }
    let cipher = RegistrationCipher::from_seed(family(profile), seed, 123456).unwrap();
    let inner = cipher.decrypt(0, &payload[480..]);
    assert!(std::str::from_utf8(&inner)
        .unwrap()
        .contains("Np-AccountId: AQIDBAUGBwg=\r\n"));
    (stream, cipher)
}

#[test]
fn all_profiles_exchange_real_udp_tcp_payloads_and_artifacts() {
    for profile in [
        RegistrationProtocolProfile::Ps4V8,
        RegistrationProtocolProfile::Ps4V9,
        RegistrationProtocolProfile::Ps4V10,
        RegistrationProtocolProfile::Ps5V1,
    ] {
        let (tcp, udp, port) = sockets();
        let peer = std::thread::spawn(move || {
            let (mut stream, cipher) = receive(tcp, udp, profile);
            let prefix = if profile == RegistrationProtocolProfile::Ps5V1 {
                "PS5"
            } else {
                "PS4"
            };
            let body=format!("{prefix}-RegistKey: 0123456789abcdef\r\nRP-Key: 00112233445566778899aabbccddeeff\r\n{prefix}-Mac: aabbccddeeff\r\n{prefix}-Nickname: Local Console\r\n");
            let encrypted = cipher.encrypt(0, body.as_bytes());
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                        encrypted.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            stream.write_all(&encrypted).unwrap();
        });
        let engine = engine(profile, port, Duration::from_secs(2));
        let RegistrationExecutionResult::Completed(artifact) =
            engine.execute(RegistrationCommand::Finalize).unwrap()
        else {
            panic!("artifact")
        };
        assert_eq!(artifact.rp_regist_key, "0123456789abcdef");
        assert_eq!(artifact.rp_key, "00112233445566778899aabbccddeeff");
        assert_eq!(artifact.server_mac, "aabbccddeeff");
        assert_eq!(
            artifact.target.as_ref().unwrap().psn_account_id.as_deref(),
            Some("AQIDBAUGBwg=")
        );
        assert_eq!(artifact.rp_key_type, 0);
        peer.join().unwrap();
    }
}

#[test]
fn empty_rejection_body_retains_registration_reason() {
    let profile = RegistrationProtocolProfile::Ps5V1;
    let (tcp, udp, port) = sockets();
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = receive(tcp, udp, profile);
        stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nRP-Application-Reason: 0x80108b09\r\n\r\n").unwrap();
    });
    let error = engine(profile, port, Duration::from_secs(2))
        .execute(RegistrationCommand::Finalize)
        .unwrap_err();
    assert!(
        matches!(error,RegistrationProtocolError::TransportRejected {status_code:403,application_reason:Some(reason),..} if reason=="0x80108b09")
    );
    peer.join().unwrap();
}

#[test]
fn cancellation_and_total_timeout_end_stalled_tcp_exchange() {
    for cancel in [true, false] {
        let profile = RegistrationProtocolProfile::Ps5V1;
        let (tcp, udp, port) = sockets();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let (_stream, _) = receive(tcp, udp, profile);
            ready_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        });
        let engine = engine(profile, port, Duration::from_millis(250));
        let worker_engine = engine.clone();
        let worker =
            std::thread::spawn(move || worker_engine.execute(RegistrationCommand::Finalize));
        ready_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let start = Instant::now();
        if cancel {
            engine.request_cancel();
        }
        let error = worker.join().unwrap().unwrap_err();
        if cancel {
            assert!(matches!(error, RegistrationProtocolError::Cancelled));
            assert!(start.elapsed() < Duration::from_millis(300));
        } else {
            assert!(matches!(error, RegistrationProtocolError::Timeout));
        }
        release_tx.send(()).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn conflicting_headers_are_rejected_before_artifact_parsing() {
    assert!(parse_response_envelope_from_header_text(
        "HTTP/1.1 200 OK\r\nContent-Length: 1\r\ncontent-length: 2\r\n\r\n"
    )
    .is_err());
    assert!(parse_response_envelope_from_header_text(
        "HTTP/1.1 200 OK\r\nPS5-Mac: aabbccddeeff\r\nPS5-Mac: 001122334455\r\n\r\n"
    )
    .is_err());
}
