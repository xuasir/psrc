use super::*;

#[test]
fn stateful_engine_should_enter_interrupted_from_ready() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let _ = engine
        .execute(ControlSessionCommand::SubmitLoginPin {
            pin: "1234".to_string(),
        })
        .expect("pin should make session ready");

    let interrupted = engine
        .execute(ControlSessionCommand::ReportTransportInterruption {
            reason: "socket closed".to_string(),
        })
        .expect("report interruption should succeed");

    assert!(matches!(
        interrupted,
        ControlSessionExecutionResult::Interrupted {
            host_id,
            message,
            interruption_reason,
            resume_attempt,
            resume_attempt_limit,
            ..
        }
            if host_id == "ps5-living-room"
                && message.contains("socket closed")
                && interruption_reason.as_deref() == Some("socket closed")
                && resume_attempt == 0
                && resume_attempt_limit == 3
    ));
}

#[test]
fn stateful_engine_should_resume_from_interrupted() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let _ = engine
        .execute(ControlSessionCommand::ReportTransportInterruption {
            reason: "network flap".to_string(),
        })
        .expect("interrupt should succeed");

    let resumed = engine
        .execute(ControlSessionCommand::Resume)
        .expect("resume should succeed");

    assert!(matches!(
        resumed,
        ControlSessionExecutionResult::AwaitingLoginPin { host_id, .. }
            if host_id == "ps5-living-room"
    ));
}

#[test]
fn stateful_engine_should_reject_resume_when_not_interrupted() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let error = engine
        .execute(ControlSessionCommand::Resume)
        .expect_err("resume without interruption should fail");
    assert!(matches!(
        error,
        ControlProtocolError::InvalidPhase(message) if message.contains("not interrupted")
    ));
}

#[test]
fn stateful_engine_should_keep_interrupted_when_resume_fails_below_limit() {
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
            Ok(ControlChannelHandshakeOutcome::Rejected {
                message: "resume handshake rejected".to_string(),
                application_reason: Some("0x80108b66".to_string()),
            }),
            Ok(ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            }),
        ])),
    };
    let mut engine = StatefulControlSessionEngine::with_transports(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
    );
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let _ = engine
        .execute(ControlSessionCommand::ReportTransportInterruption {
            reason: "test interruption".to_string(),
        })
        .expect("interrupt should succeed");

    let first_resume = engine
        .execute(ControlSessionCommand::Resume)
        .expect("resume should return interrupted when first retry fails");
    assert!(matches!(
        first_resume,
        ControlSessionExecutionResult::Interrupted {
            message,
            interruption_reason,
            resume_attempt,
            resume_attempt_limit,
            ..
        }
            if message.contains("resume attempt 1/3 failed")
                && interruption_reason.as_deref() == Some("test interruption")
                && resume_attempt == 1
                && resume_attempt_limit == 3
    ));

    let second_resume = engine
        .execute(ControlSessionCommand::Resume)
        .expect("second resume should succeed");
    assert!(matches!(
        second_resume,
        ControlSessionExecutionResult::AwaitingLoginPin { host_id, .. } if host_id == "ps5-living-room"
    ));
}

#[test]
fn stateful_engine_should_fail_and_clear_context_after_resume_limit_exceeded() {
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
            Ok(ControlChannelHandshakeOutcome::Rejected {
                message: "resume rejected a".to_string(),
                application_reason: None,
            }),
            Ok(ControlChannelHandshakeOutcome::Rejected {
                message: "resume rejected b".to_string(),
                application_reason: None,
            }),
            Ok(ControlChannelHandshakeOutcome::Rejected {
                message: "resume rejected c".to_string(),
                application_reason: None,
            }),
            Ok(ControlChannelHandshakeOutcome::Rejected {
                message: "resume rejected d".to_string(),
                application_reason: None,
            }),
        ])),
    };
    let mut engine = StatefulControlSessionEngine::with_transports(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
    );
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let _ = engine
        .execute(ControlSessionCommand::ReportTransportInterruption {
            reason: "test interruption".to_string(),
        })
        .expect("interrupt should succeed");

    for attempt in 1..=3_u32 {
        let resumed = engine
            .execute(ControlSessionCommand::Resume)
            .expect("resume should keep interrupted before limit exceeded");
        assert!(matches!(
            resumed,
            ControlSessionExecutionResult::Interrupted {
                message,
                interruption_reason,
                resume_attempt,
                resume_attempt_limit,
                ..
            }
                if message.contains(&format!("resume attempt {attempt}/3 failed"))
                    && interruption_reason.as_deref() == Some("test interruption")
                    && resume_attempt == attempt
                    && resume_attempt_limit == 3
        ));
    }

    let final_resume = engine
        .execute(ControlSessionCommand::Resume)
        .expect("final resume should fail after exceeding limit");
    assert!(matches!(
        final_resume,
        ControlSessionExecutionResult::Failed { message, .. }
            if message.contains("resume exceeded limit (3)")
    ));

    let error_after_cleared = engine
        .execute(ControlSessionCommand::Resume)
        .expect_err("resume should be invalid after context cleared");
    assert!(matches!(
        error_after_cleared,
        ControlProtocolError::InvalidPhase(message) if message.contains("not interrupted")
    ));
}

#[test]
fn apply_signal_transport_restored_should_trigger_resume_flow() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let _ = engine
        .execute(ControlSessionCommand::ApplySignal {
            signal: ControlSignal::TransportInterrupted {
                reason: "signal interrupted".to_string(),
            },
        })
        .expect("transport interrupted should succeed");

    let restored = engine
        .execute(ControlSessionCommand::ApplySignal {
            signal: ControlSignal::TransportRestored,
        })
        .expect("transport restored should resume");

    assert!(matches!(
        restored,
        ControlSessionExecutionResult::AwaitingLoginPin { host_id, .. }
            if host_id == "ps5-living-room"
    ));
}

#[test]
fn poll_control_signal_should_auto_drive_interrupted_to_authenticating() {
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
    let _ = engine
        .execute(ControlSessionCommand::ReportTransportInterruption {
            reason: "network wobble".to_string(),
        })
        .expect("interrupt should succeed");

    let polled = engine
        .execute(ControlSessionCommand::PollControlSignal)
        .expect("poll should apply transport restored signal");
    assert!(matches!(
        polled,
        ControlSessionExecutionResult::AwaitingLoginPin { host_id, .. }
            if host_id == "ps5-living-room"
    ));
}
