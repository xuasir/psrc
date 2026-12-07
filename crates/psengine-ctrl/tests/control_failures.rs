#[allow(dead_code)]
mod support;
use app_core::RemotePlayProtocolProfile as Profile;
use psengine_ctrl::*;
use std::{io::Write, sync::mpsc, time::Duration};
use support::*;

#[test]
fn nonce_handoff_waits_for_control_listener_without_reissuing_session() {
    let listener = listener();
    let address = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let mut stream = accept(&listener);
        assert!(read_header(&mut stream).contains("/sess/init"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\n\r\n")
            .unwrap();
        drop(stream);
        drop(listener);
        // 主机取得 nonce 后切换控制监听；期间 TCP 明确拒绝。
        std::thread::sleep(Duration::from_millis(80));
        let listener = std::net::TcpListener::bind(address).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut control = accept(&listener);
        assert!(read_header(&mut control).contains("/sess/ctrl"));
        control
            .write_all(b"HTTP/1.1 403 Forbidden\r\nRP-Application-Reason: 80108b02\r\n\r\n")
            .unwrap();
    });
    let mut engine = LanControlSessionEngine::with_config(config(Duration::from_secs(1)));
    engine
        .execute(ControlSessionCommand::Start(request(
            Profile::Ps5V1,
            address.port(),
        )))
        .unwrap();
    let result = wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Failed { .. })
    });
    assert!(
        matches!(&result, ControlSessionExecutionResult::Failed { application_reason: Some(reason), .. } if reason == "80108b02"),
        "{result:?}"
    );
    peer.join().unwrap();
}

#[test]
fn known_version_mismatch_retries_once_with_matching_crypto_family() {
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut first = accept(&listener);
        let header = read_header(&mut first);
        assert!(header.contains("Rp-Version: 10.0\r\n"));
        first.write_all(b"HTTP/1.1 400 Bad Request\r\nRP-Version: 5.0\r\nRP-Application-Reason: 0x80108bff\r\n\r\n").unwrap();
        drop(first);
        let mut peer = Peer::handshake(&listener, Profile::Ps4V9, [0; 16]);
        let mut bytes = peer.response(Profile::Ps4V9);
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        peer.stream.write_all(&bytes).unwrap();
        released.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps4V10, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn rejected_session_and_malformed_nonce_preserve_terminal_diagnostics() {
    for response in [
        b"HTTP/1.1 403 Forbidden\r\nRP-Version: 9.0\r\nRP-Application-Reason: 0x80108b02\r\n\r\n"
            .as_slice(),
        b"HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODx==\r\n\r\n".as_slice(),
    ] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let peer = std::thread::spawn(move || {
            let mut stream = accept(&listener);
            read_header(&mut stream);
            stream.write_all(response).unwrap();
        });
        let mut engine = LanControlSessionEngine::default();
        engine
            .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
            .unwrap();
        let result = wait_for(&mut engine, |r| {
            matches!(r, ControlSessionExecutionResult::Failed { .. })
        });
        if response.starts_with(b"HTTP/1.1 403") {
            assert!(
                matches!(result, ControlSessionExecutionResult::Failed { application_reason: Some(reason), .. } if reason == "0x80108b02")
            );
        } else {
            assert!(
                matches!(result, ControlSessionExecutionResult::Failed { message, .. } if message.contains("Base64"))
            );
        }
        peer.join().unwrap();
    }
}

#[test]
fn malformed_or_truncated_ctrl_frames_fail_without_authenticating() {
    for frame in [
        vec![0, 1, 0, 1, 0, 1, 0, 0],
        vec![0, 0, 0, 1, 0, 5, 0, 0],
        vec![0, 0, 0, 0, 0, 1, 0, 1],
    ] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [0; 16]);
            let mut bytes = peer.response(Profile::Ps5V1);
            bytes.extend(frame);
            peer.stream.write_all(&bytes).unwrap();
        });
        let mut engine = LanControlSessionEngine::default();
        engine
            .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
            .unwrap();
        wait_for(&mut engine, |r| {
            matches!(r, ControlSessionExecutionResult::Failed { .. })
        });
        assert!(engine.session_info().is_none());
        peer.join().unwrap();
    }
}
