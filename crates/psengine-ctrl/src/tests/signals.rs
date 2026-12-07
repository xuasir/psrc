use super::*;

#[test]
fn apply_signal_authenticated_should_move_awaiting_pin_to_ready() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");

    let ready = engine
        .execute(ControlSessionCommand::ApplySignal {
            signal: ControlSignal::Authenticated,
        })
        .expect("authenticated signal should set ready");

    assert!(matches!(
        ready,
        ControlSessionExecutionResult::Ready { host_id, .. } if host_id == "ps5-living-room"
    ));
}

#[test]
fn apply_signal_login_pin_requested_should_update_pin_incorrect_flag() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");

    let awaiting = engine
        .execute(ControlSessionCommand::ApplySignal {
            signal: ControlSignal::LoginPinRequested {
                pin_incorrect: true,
            },
        })
        .expect("login pin requested should keep awaiting state");

    assert!(matches!(
        awaiting,
        ControlSessionExecutionResult::AwaitingLoginPin {
            host_id,
            pin_incorrect,
            ..
        } if host_id == "ps5-living-room" && pin_incorrect
    ));
}

#[test]
fn poll_control_signal_should_reuse_apply_signal_flow_and_transition_to_ready() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![Ok(
            ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            },
        )])),
    };
    let poll_count = Arc::new(Mutex::new(0_u32));
    let signal_source = SequencedControlSignalSource {
        signals: Arc::new(Mutex::new(vec![Some(ControlSignal::Authenticated)])),
        polls: Arc::clone(&poll_count),
    };
    let mut engine = StatefulControlSessionEngine::with_tcp_transports_and_signal_source_for_test(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
        Box::new(signal_source),
    );

    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");

    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("poll should succeed");

    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Ready { host_id, .. } if host_id == "ps5-living-room"
    ));
    assert_eq!(
        *poll_count.lock().expect("lock should succeed"),
        1,
        "active state poll should call signal source exactly once"
    );
}

#[test]
fn poll_control_signal_should_not_call_signal_source_when_idle() {
    let poll_count = Arc::new(Mutex::new(0_u32));
    let signal_source = SequencedControlSignalSource {
        signals: Arc::new(Mutex::new(vec![Some(ControlSignal::Authenticated)])),
        polls: Arc::clone(&poll_count),
    };
    let mut engine = StatefulControlSessionEngine::with_transports_and_signal_source(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(crate::StubSessionRequestTransport),
        Box::new(crate::StubControlChannelTransport),
        Box::new(signal_source),
    );

    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("poll should return noop in idle");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Noop { host_id, .. } if host_id.is_none()
    ));
    assert_eq!(
        *poll_count.lock().expect("lock should succeed"),
        0,
        "idle poll should not touch signal source"
    );
}

#[test]
fn poll_control_signal_should_call_signal_source_when_active_without_signal() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![Ok(
            ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            },
        )])),
    };
    let poll_count = Arc::new(Mutex::new(0_u32));
    let signal_source = SequencedControlSignalSource {
        signals: Arc::new(Mutex::new(vec![None])),
        polls: Arc::clone(&poll_count),
    };
    let mut engine = StatefulControlSessionEngine::with_tcp_transports_and_signal_source_for_test(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
        Box::new(signal_source),
    );

    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("active poll should succeed");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Noop {
            host_id: Some(host_id),
            ..
        } if host_id == "ps5-living-room"
    ));
    assert_eq!(
        *poll_count.lock().expect("lock should succeed"),
        1,
        "active poll should touch signal source"
    );
}

#[test]
fn queue_control_signal_source_should_poll_in_fifo_order() {
    let (mut source, sink) = QueueControlSignalSource::new();
    sink.push_signal(ControlSignal::LoginPinRequested {
        pin_incorrect: false,
    })
    .expect("first push should succeed");
    sink.push_signal(ControlSignal::Authenticated)
        .expect("second push should succeed");

    let first = source.poll_signal().expect("first poll should succeed");
    let second = source.poll_signal().expect("second poll should succeed");
    let third = source.poll_signal().expect("third poll should succeed");

    assert!(matches!(
        first,
        Some(ControlSignal::LoginPinRequested {
            pin_incorrect: false
        })
    ));
    assert!(matches!(second, Some(ControlSignal::Authenticated)));
    assert!(third.is_none());
}

#[test]
fn queue_control_signal_source_reset_should_clear_pending_signals() {
    let (mut source, sink) = QueueControlSignalSource::new();
    sink.push_signal(ControlSignal::Authenticated)
        .expect("push should succeed");
    source.reset().expect("reset should succeed");

    let polled = source.poll_signal().expect("poll should succeed");
    assert!(polled.is_none());
}

#[test]
fn poll_control_signal_should_consume_signal_from_queue_sink() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![Ok(
            ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            },
        )])),
    };
    let (mut engine, sink) = StatefulControlSessionEngine::with_transports_and_signal_queue(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
    );

    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    sink.push_signal(ControlSignal::Authenticated)
        .expect("queue push should succeed");

    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("poll should consume queued signal");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Ready { host_id, .. } if host_id == "ps5-living-room"
    ));
}

#[test]
fn start_should_reset_signal_queue_and_drop_stale_signal_from_previous_session() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![
            Ok(ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            }),
            Ok(ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            }),
        ])),
    };
    let (mut engine, sink) = StatefulControlSessionEngine::with_transports_and_signal_queue(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
    );
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("first start should succeed");
    sink.push_signal(ControlSignal::Authenticated)
        .expect("stale signal push should succeed");
    let _ = engine
        .execute(ControlSessionCommand::Disconnect)
        .expect("disconnect should succeed");

    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("second start should succeed");
    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("poll should succeed");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Noop { message, .. }
            if message == "Control signal source has no pending signal"
    ));
}

#[test]
fn poll_control_signal_should_ignore_phase_mismatch_signal_with_noop() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![Ok(
            ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            },
        )])),
    };
    let signal_source = SequencedControlSignalSource {
        signals: Arc::new(Mutex::new(vec![Some(ControlSignal::TransportRestored)])),
        polls: Arc::new(Mutex::new(0_u32)),
    };
    let mut engine = StatefulControlSessionEngine::with_tcp_transports_and_signal_source_for_test(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
        Box::new(signal_source),
    );
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");

    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("mismatched signal should be ignored");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::Noop {
            host_id: Some(host_id),
            message,
            ..
        } if host_id == "ps5-living-room" && message.contains("phase mismatch")
    ));
}
