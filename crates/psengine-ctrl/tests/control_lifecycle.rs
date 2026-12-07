mod support;
use app_core::RemotePlayProtocolProfile as Profile;
use psengine_ctrl::*;
use std::{
    io::Write,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;

fn assert_auth_gates(engine: &mut LanControlSessionEngine, port: u16) {
    for command in [
        ControlSessionCommand::Configure(ControlSessionOptions::default()),
        ControlSessionCommand::Start(request(Profile::Ps5V1, port)),
        ControlSessionCommand::SendControl(ControlCommand::GoHome),
        ControlSessionCommand::Resume,
        ControlSessionCommand::ApplySignal {
            signal: ControlSignal::Authenticated,
        },
    ] {
        assert!(engine.execute(command).is_err());
    }
}

#[test]
fn authentication_gates_and_submitted_pin_cancellation_recycle_the_socket() {
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (allow, allowed) = mpsc::channel();
    let (pin, received_pin) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [7; 16]);
        let bytes = peer.response(Profile::Ps5V1);
        peer.stream.write_all(&bytes).unwrap();
        allowed.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut bytes = peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX");
        bytes.extend(peer.frame(4, &[]));
        peer.stream.write_all(&bytes).unwrap();
        assert_eq!(peer.read_frame(), (0x8004, b"0007".to_vec()));
        pin.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(2)).unwrap();
        // 取消之后到达的旧认证帧随已回收连接终结。
        let bytes = peer.frame(5, &[0]);
        let _ = peer.stream.write_all(&bytes);
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
        .unwrap();
    assert_auth_gates(&mut engine, port);
    assert!(engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .is_err());
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Authenticating { .. })
    });
    assert_auth_gates(&mut engine, port);
    allow.send(()).unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::AwaitingLoginPin { .. })
    });
    assert_auth_gates(&mut engine, port);
    for value in ["", "123", "12345", "12a4", "１２３４"] {
        assert!(engine
            .execute(ControlSessionCommand::SubmitLoginPin { pin: value.into() })
            .is_err());
    }
    engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .unwrap();
    received_pin.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_auth_gates(&mut engine, port);
    assert!(engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .is_err());
    let now = Instant::now();
    engine
        .execute(ControlSessionCommand::CancelPending)
        .unwrap();
    assert!(now.elapsed() < Duration::from_millis(400));
    assert!(engine.control_context().is_none());
    release.send(()).unwrap();
    peer.join().unwrap();
    assert!(matches!(
        engine
            .execute(ControlSessionCommand::PollControlSignal)
            .unwrap(),
        ControlSessionExecutionResult::Noop { host_id: None, .. }
    ));
    assert!(engine.execute(ControlSessionCommand::Resume).is_err());
    engine
        .execute(ControlSessionCommand::Configure(
            ControlSessionOptions::default(),
        ))
        .unwrap();
}

#[test]
fn cancelling_ready_context_and_queued_events_restarts_with_new_nonce_and_identity() {
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (allow, allowed) = mpsc::channel();
    let (queued, event_queued) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        for generation in 0..2 {
            let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [7 + generation; 16]);
            let mut bytes = peer.response(Profile::Ps5V1);
            bytes.extend(peer.frame(
                0x33,
                if generation == 0 {
                    b"JABCDEFGHIJKLMNOPQRSTUVWX"
                } else {
                    b"JZYXWVUTSRQPONMLKJIHGFEDC"
                },
            ));
            peer.stream.write_all(&bytes).unwrap();
            for _ in 0..7 {
                peer.read_frame();
            }
            if generation == 0 {
                allowed.recv_timeout(Duration::from_secs(2)).unwrap();
                let mut bytes = peer.frame(0x22, &[]);
                bytes.extend(peer.frame(0xfe, &[]));
                peer.stream.write_all(&bytes).unwrap();
                assert_eq!(peer.read_frame(), (0x1fe, vec![]));
                queued.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(2)).unwrap();
            } else {
                assert_eq!(
                    peer.read_frame(),
                    (0x14, vec![0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
                );
                released.recv_timeout(Duration::from_secs(2)).unwrap();
            }
        }
    });
    let mut engine = LanControlSessionEngine::default();
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    assert!(engine
        .execute(ControlSessionCommand::SendControl(
            ControlCommand::SetKeyboardText("text".into())
        ))
        .is_err());
    allow.send(()).unwrap();
    event_queued.recv_timeout(Duration::from_secs(2)).unwrap();
    engine
        .execute(ControlSessionCommand::CancelPending)
        .unwrap();
    assert!(engine.control_context().is_none());
    assert!(matches!(
        engine
            .execute(ControlSessionCommand::PollControlSignal)
            .unwrap(),
        ControlSessionExecutionResult::Noop { .. }
    ));
    release.send(()).unwrap();
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
        .unwrap();
    let result = wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    assert!(
        matches!(result, ControlSessionExecutionResult::ControlReady { context, session_id, .. } if context.session_nonce == Some([8; 16]) && session_id == "ZYXWVUTSRQPONMLKJIHGFEDC")
    );
    engine
        .execute(ControlSessionCommand::SendControl(ControlCommand::GoHome))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(
            r,
            ControlSessionExecutionResult::ProtocolEvent {
                event: ControlEvent::HomeSubmitted,
                ..
            }
        )
    });
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn critical_login_frames_after_ready_fail_and_clear_control_context() {
    for (kind, payload) in [(5, vec![]), (5, vec![2]), (4, vec![])] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (allow, allowed) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [7; 16]);
            let mut bytes = peer.response(Profile::Ps5V1);
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            peer.stream.write_all(&bytes).unwrap();
            allowed.recv_timeout(Duration::from_secs(2)).unwrap();
            let bytes = peer.frame(kind, &payload);
            peer.stream.write_all(&bytes).unwrap();
            released.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let mut engine = LanControlSessionEngine::default();
        engine
            .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
            .unwrap();
        wait_for(&mut engine, |r| {
            matches!(r, ControlSessionExecutionResult::ControlReady { .. })
        });
        allow.send(()).unwrap();
        wait_for(&mut engine, |r| {
            matches!(r, ControlSessionExecutionResult::Failed { .. })
        });
        assert!(engine.control_context().is_none());
        assert!(engine.execute(ControlSessionCommand::Resume).is_err());
        engine
            .execute(ControlSessionCommand::Configure(
                ControlSessionOptions::default(),
            ))
            .unwrap();
        release.send(()).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn submitted_pin_deadline_requires_host_confirmation_and_terminates() {
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [7; 16]);
        let mut bytes = peer.response(Profile::Ps5V1);
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        bytes.extend(peer.frame(4, &[]));
        peer.stream.write_all(&bytes).unwrap();
        assert_eq!(peer.read_frame(), (0x8004, b"0007".to_vec()));
        released.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::with_config(config(Duration::from_millis(150)));
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::AwaitingLoginPin { .. })
    });
    engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .unwrap();
    let result = wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Failed { .. })
    });
    assert!(
        matches!(result, ControlSessionExecutionResult::Failed { message, .. } if message.contains("超时"))
    );
    assert!(engine.control_context().is_none());
    release.send(()).unwrap();
    peer.join().unwrap();
}
