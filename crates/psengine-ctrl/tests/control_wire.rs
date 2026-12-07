mod support;
use app_core::RemotePlayProtocolProfile as Profile;
use psengine_ctrl::*;
use std::{
    io::Write,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;

#[test]
fn all_profiles_keep_ctrl_socket_and_confirm_actual_session_id_and_heartbeat() {
    for profile in [
        Profile::Ps4V8,
        Profile::Ps4V9,
        Profile::Ps4V10,
        Profile::Ps5V1,
    ] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (release, released) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(&listener, profile, std::array::from_fn(|i| i as u8));
            let mut bytes = peer.response(profile);
            bytes.extend(peer.frame(0x1111, b"extension"));
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            bytes.extend(peer.frame(0xfe, &[]));
            peer.stream.write_all(&bytes).unwrap();
            assert_eq!(peer.read_frame(), (0x1fe, vec![]));
            released.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let mut engine = LanControlSessionEngine::default();
        assert!(matches!(
            engine
                .execute(ControlSessionCommand::Start(request(profile, port)))
                .unwrap(),
            ControlSessionExecutionResult::Connecting { .. }
        ));
        let result = wait_for(&mut engine, |result| {
            matches!(result, ControlSessionExecutionResult::ControlReady { .. })
        });
        assert!(
            matches!(result, ControlSessionExecutionResult::ControlReady { ref session_id, server_type: Some(_), prohibited: true, .. } if session_id == "ABCDEFGHIJKLMNOPQRSTUVWX")
        );
        assert!(engine.session_info().is_some());
        assert!(engine
            .execute(ControlSessionCommand::ApplySignal {
                signal: ControlSignal::Authenticated
            })
            .is_err());
        engine.execute(ControlSessionCommand::Disconnect).unwrap();
        assert!(engine.session_info().is_none());
        release.send(()).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn login_pin_is_encrypted_and_only_host_reply_confirms_authentication() {
    let profile = Profile::Ps5V1;
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(&listener, profile, std::array::from_fn(|i| i as u8));
        let mut bytes = peer.response(profile);
        // ID 和 PIN 请求在同次读取中到达；控制就绪需要主机完成 PIN 确认。
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        bytes.extend(peer.frame(4, &[]));
        peer.stream.write_all(&bytes).unwrap();
        assert_eq!(peer.read_frame(), (0x8004, b"9999".to_vec()));
        let mut bytes = peer.frame(5, &[1]);
        bytes.extend(peer.frame(0xfe, &[]));
        peer.stream.write_all(&bytes[..5]).unwrap();
        peer.stream.write_all(&bytes[5..]).unwrap();
        assert_eq!(peer.read_frame(), (0x1fe, vec![]));
        assert_eq!(peer.read_frame(), (0x8004, b"0007".to_vec()));
        let bytes = peer.frame(5, &[0]);
        peer.stream.write_all(&bytes).unwrap();
        released.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(profile, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(
            r,
            ControlSessionExecutionResult::AwaitingLoginPin {
                pin_incorrect: false,
                ..
            }
        )
    });
    assert!(engine.session_info().is_none());
    assert!(engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "12xx".into() })
        .is_err());
    assert!(matches!(
        engine
            .execute(ControlSessionCommand::SubmitLoginPin { pin: "9999".into() })
            .unwrap(),
        ControlSessionExecutionResult::Authenticating { .. }
    ));
    assert!(engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "9999".into() })
        .is_err());
    wait_for(&mut engine, |r| {
        matches!(
            r,
            ControlSessionExecutionResult::AwaitingLoginPin {
                pin_incorrect: true,
                ..
            }
        )
    });
    engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn cancellation_and_total_deadline_end_stalled_session_request() {
    for cancel in [true, false] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (ready, started) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut stream = accept(&listener);
            read_header(&mut stream);
            ready.send(()).unwrap();
            released.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let mut engine = LanControlSessionEngine::with_config(config(Duration::from_millis(150)));
        engine
            .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
            .unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        if cancel {
            let start = Instant::now();
            engine
                .execute(ControlSessionCommand::CancelPending)
                .unwrap();
            assert!(start.elapsed() < Duration::from_millis(300));
            assert!(matches!(
                engine
                    .execute(ControlSessionCommand::PollControlSignal)
                    .unwrap(),
                ControlSessionExecutionResult::Noop { .. }
            ));
        } else {
            let result = wait_for(&mut engine, |r| {
                matches!(r, ControlSessionExecutionResult::Failed { .. })
            });
            assert!(
                matches!(result, ControlSessionExecutionResult::Failed { message, .. } if message.contains("超时"))
            );
        }
        release.send(()).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn eof_then_resume_requests_new_nonce_and_resets_both_counters() {
    let profile = Profile::Ps4V10;
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (close, closed) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        for generation in 0..2 {
            let mut peer = Peer::handshake(
                &listener,
                profile,
                std::array::from_fn(|i| i as u8 + generation),
            );
            let mut bytes = peer.response(profile);
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            peer.stream.write_all(&bytes).unwrap();
            if generation == 0 {
                closed.recv_timeout(Duration::from_secs(2)).unwrap();
            } else {
                released.recv_timeout(Duration::from_secs(2)).unwrap();
            }
        }
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(profile, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    close.send(()).unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Interrupted { .. })
    });
    assert!(engine.session_info().is_none());
    engine.execute(ControlSessionCommand::Resume).unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn failed_reconnections_stop_at_the_resume_limit() {
    let profile = Profile::Ps4V10;
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (close, closed) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(&listener, profile, [0; 16]);
        let mut bytes = peer.response(profile);
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        peer.stream.write_all(&bytes).unwrap();
        closed.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(profile, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    close.send(()).unwrap();
    peer.join().unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Interrupted { .. })
    });
    for attempt in 1..=3 {
        engine.execute(ControlSessionCommand::Resume).unwrap();
        let result = wait_for(&mut engine, |r| {
            matches!(
                r,
                ControlSessionExecutionResult::Interrupted { .. }
                    | ControlSessionExecutionResult::Failed { .. }
            )
        });
        if attempt < 3 {
            assert!(
                matches!(result, ControlSessionExecutionResult::Interrupted { resume_attempt, .. } if resume_attempt == attempt)
            );
        } else {
            assert!(matches!(
                result,
                ControlSessionExecutionResult::Failed { .. }
            ));
        }
    }
    assert!(engine.execute(ControlSessionCommand::Resume).is_err());
}
