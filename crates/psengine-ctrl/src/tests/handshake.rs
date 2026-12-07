use super::*;

#[test]
fn stateful_engine_should_request_login_pin_on_start_by_default() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");

    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin {
            host_id,
            pin_incorrect,
            reported_rp_version,
            ..
        }
            if host_id == "ps5-living-room" && !pin_incorrect
                && reported_rp_version.as_deref() == Some("10.0")
    ));
}

#[test]
fn stateful_engine_should_report_failure_when_configured() {
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::FailOnStart,
        Box::new(crate::StubSessionRequestTransport),
    );
    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("engine should return a domain failure result");

    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed { host_id, application_reason, .. }
            if host_id.as_deref() == Some("ps5-living-room")
                && application_reason.as_deref() == Some("0x80108b00")
    ));
}

#[test]
fn stateful_engine_should_reject_incorrect_pin_before_ready() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let result = engine
        .execute(ControlSessionCommand::SubmitLoginPin {
            pin: "0000".to_string(),
        })
        .expect("pin submit should produce retry state");

    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin { pin_incorrect, .. } if pin_incorrect
    ));
}

#[test]
fn stateful_engine_should_become_ready_after_correct_pin() {
    let mut engine = StatefulControlSessionEngine::simulated();
    let _ = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    let result = engine
        .execute(ControlSessionCommand::SubmitLoginPin {
            pin: "1234".to_string(),
        })
        .expect("pin submit should succeed");

    assert!(matches!(
        result,
        ControlSessionExecutionResult::Ready { host_id, .. } if host_id == "ps5-living-room"
    ));
}

#[test]
fn stateful_engine_should_use_external_transport_response() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let transport = RecordingFakeTransport {
        observed: Arc::clone(&observed),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin { .. }
    ));

    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].host, "192.168.50.28");
    assert!(captured[0]
        .request_header_text
        .starts_with("GET /sie/ps4/rp/sess/init HTTP/1.1\r\n"));
}

#[test]
fn stateful_engine_should_retry_once_after_version_mismatch_then_succeed() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let transport = SequencedFakeTransport {
            observed: Arc::clone(&observed),
            responses: Arc::new(Mutex::new(vec![
                "HTTP/1.1 400 Bad Request\r\nRP-Version: 9.0\r\nRP-Application-Reason: 0x80108bff\r\n\r\n"
                    .to_string(),
                "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 9.0\r\n\r\n"
                    .to_string(),
            ])),
        };
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin {
            reported_rp_version, ..
        } if reported_rp_version.as_deref() == Some("9.0")
    ));
    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 2);
    assert!(captured[0]
        .request_header_text
        .contains("Rp-Version: 10.0\r\n"));
    assert!(captured[1]
        .request_header_text
        .contains("Rp-Version: 9.0\r\n"));
}

#[test]
fn stateful_engine_should_retry_with_9_when_reported_version_is_5() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let transport = SequencedFakeTransport {
            observed: Arc::clone(&observed),
            responses: Arc::new(Mutex::new(vec![
                "HTTP/1.1 400 Bad Request\r\nRP-Version: 5.0\r\nRP-Application-Reason: 0x80108bff\r\n\r\n"
                    .to_string(),
                "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 9.0\r\n\r\n"
                    .to_string(),
            ])),
        };
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin {
            reported_rp_version, ..
        } if reported_rp_version.as_deref() == Some("9.0")
    ));
    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 2);
    assert!(captured[0]
        .request_header_text
        .contains("Rp-Version: 10.0\r\n"));
    assert!(captured[1]
        .request_header_text
        .contains("Rp-Version: 9.0\r\n"));
}

#[test]
fn stateful_engine_should_retry_when_transport_unavailable_once_then_succeed() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let transport = SequencedResultTransport {
        observed: Arc::clone(&observed),
        responses: Arc::new(Mutex::new(vec![
            Err(ControlProtocolError::Unavailable),
            Ok(
                "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                    .to_string(),
            ),
        ])),
    };
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed after retry");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin { .. }
    ));
    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 2);
}

#[test]
fn stateful_engine_should_fail_when_transport_unavailable_exceeds_retry_limit() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let transport = SequencedResultTransport {
        observed: Arc::clone(&observed),
        responses: Arc::new(Mutex::new(vec![
            Err(ControlProtocolError::Unavailable),
            Err(ControlProtocolError::Unavailable),
        ])),
    };
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should return a domain failure");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed { ref message, .. }
            if message.contains("transport failed")
    ));
    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 2);
}

#[test]
fn stateful_engine_should_retry_control_handshake_once_then_succeed() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let observed = Arc::new(Mutex::new(Vec::new()));
    let control_transport = SequencedControlTransport {
        observed: Arc::clone(&observed),
        outcomes: Arc::new(Mutex::new(vec![
            Err(ControlProtocolError::Unavailable),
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

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should succeed");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::AwaitingLoginPin { .. }
    ));
    let captured = observed.lock().expect("lock should succeed");
    assert_eq!(captured.len(), 2);
}

#[test]
fn stateful_engine_should_fail_when_control_handshake_rejected() {
    let session_transport = RecordingFakeTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        response:
            "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n"
                .to_string(),
    };
    let control_transport = SequencedControlTransport {
        observed: Arc::new(Mutex::new(Vec::new())),
        outcomes: Arc::new(Mutex::new(vec![Ok(
            ControlChannelHandshakeOutcome::Rejected {
                message: "Control channel rejected by remote host".to_string(),
                application_reason: Some("0x80108b23".to_string()),
            },
        )])),
    };
    let mut engine = StatefulControlSessionEngine::with_transports(
        ControlSessionMode::RequireLoginPinOnStart,
        Box::new(session_transport),
        Box::new(control_transport),
    );

    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should return failure");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed {
            message,
            application_reason,
            ..
        } if message == "Control channel rejected by remote host"
            && application_reason.as_deref() == Some("0x80108b23")
    ));
}
