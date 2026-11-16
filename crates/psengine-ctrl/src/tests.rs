use std::sync::{Arc, Mutex};

use super::{
    build_session_request, evaluate_session_response,
    parse_session_response_envelope_from_header_text, ControlChannelHandshakeOutcome,
    ControlChannelHandshakeRequest, ControlChannelTransport, ControlProtocolError,
    ControlSessionCommand, ControlSessionEngine, ControlSessionExecutionResult, ControlSessionMode,
    ControlSessionStartRequest, ControlSignal, ControlSignalSource, QueueControlSignalSource,
    SessionRequestBuildInput, SessionRequestResult, SessionRequestTransport,
    SessionRequestTransportRequest, StatefulControlSessionEngine,
};

fn request() -> ControlSessionStartRequest {
    ControlSessionStartRequest {
        launch_request: app_core::SessionLaunchRequest {
            host_id: "ps5-living-room".to_string(),
            host_address: "192.168.50.28".to_string(),
            platform: app_core::HostPlatform::Ps5,
            credentials: app_core::SessionCredentialMaterial {
                rp_regist_key: "00112233445566778899aabbccddeeff".to_string(),
                rp_key: "445566778899aabbccddeeff00112233".to_string(),
                rp_key_type: 5,
                server_mac: "aabbccddeeff".to_string(),
            },
            server_nickname: Some("Living Room PS5".to_string()),
            ap_ssid: None,
            ap_bssid: None,
            ap_key: None,
            ap_name: None,
            created_at: "2026-03-27T12:00:00Z".to_string(),
        },
        host_name: "Living Room PS5".to_string(),
    }
}

#[test]
fn stateful_engine_should_request_login_pin_on_start_by_default() {
    let mut engine = StatefulControlSessionEngine::new();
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
        Box::new(super::StubSessionRequestTransport),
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
    let mut engine = StatefulControlSessionEngine::new();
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
    let mut engine = StatefulControlSessionEngine::new();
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
fn build_session_request_should_follow_psengine_headers() {
    let output = build_session_request(&SessionRequestBuildInput {
        host: "192.168.50.28".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps5,
        rp_regist_key: "00112233".to_string(),
        rp_version: "10.0".to_string(),
    })
    .expect("build should pass");
    assert_eq!(output.request_path, "/sie/ps5/rp/sess/init");
    assert!(output
        .request_header_text
        .starts_with("GET /sie/ps5/rp/sess/init HTTP/1.1\r\n"));
    assert!(output
        .request_header_text
        .contains("Host: 192.168.50.28:9295\r\n"));
    assert!(output
        .request_header_text
        .contains("User-Agent: remoteplay Windows\r\n"));
    assert!(output.request_header_text.contains("Connection: close\r\n"));
    assert!(output.request_header_text.contains("Content-Length: 0\r\n"));
    assert!(output
        .request_header_text
        .contains("RP-Registkey: 00112233\r\n"));
    assert!(output.request_header_text.contains("Rp-Version: 10.0\r\n"));
}

#[test]
fn build_session_request_should_choose_ps4_legacy_path_for_8_or_9() {
    let ps4_v9 = build_session_request(&SessionRequestBuildInput {
        host: "host-a".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps4,
        rp_regist_key: "key".to_string(),
        rp_version: "9.0".to_string(),
    })
    .expect("build should pass");
    assert_eq!(ps4_v9.request_path, "/sce/rp/session");

    let ps4_v10 = build_session_request(&SessionRequestBuildInput {
        host: "host-a".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps4,
        rp_regist_key: "key".to_string(),
        rp_version: "10.0".to_string(),
    })
    .expect("build should pass");
    assert_eq!(ps4_v10.request_path, "/sie/ps4/rp/sess/init");
}

#[test]
fn parse_and_evaluate_session_response_should_succeed_with_valid_nonce() {
    let envelope = parse_session_response_envelope_from_header_text(
        "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: 10.0\r\n\r\n",
    )
    .expect("parse should pass");
    let result = evaluate_session_response("10.0", envelope);
    assert!(matches!(
        result,
        SessionRequestResult::Success { reported_rp_version, .. }
            if reported_rp_version.as_deref() == Some("10.0")
    ));
}

#[test]
fn parse_and_evaluate_session_response_should_fail_for_invalid_nonce() {
    let envelope = parse_session_response_envelope_from_header_text(
        "HTTP/1.1 200 OK\r\nRP-Nonce: invalid**\r\nRP-Version: 10.0\r\n\r\n",
    )
    .expect("parse should pass");
    let result = evaluate_session_response("10.0", envelope);
    assert!(matches!(result, SessionRequestResult::NonceInvalid { .. }));
}

#[test]
fn parse_and_evaluate_session_response_should_detect_version_mismatch() {
    let envelope = parse_session_response_envelope_from_header_text(
        "HTTP/1.1 400 Bad Request\r\nRP-Version: 9.0\r\nRP-Application-Reason: 0x80108bff\r\n\r\n",
    )
    .expect("parse should pass");
    let result = evaluate_session_response("10.0", envelope);
    assert!(matches!(
        result,
        SessionRequestResult::VersionMismatch { reported_rp_version, .. }
            if reported_rp_version == "9.0"
    ));
}

#[test]
fn parse_and_evaluate_session_response_should_report_application_reason() {
    let envelope = parse_session_response_envelope_from_header_text(
        "HTTP/1.1 503 Service Unavailable\r\nRP-Application-Reason: 0x80108b00\r\n\r\n",
    )
    .expect("parse should pass");
    let result = evaluate_session_response("10.0", envelope);
    assert!(matches!(
        result,
        SessionRequestResult::ApplicationRejected { application_reason, .. }
            if application_reason == "0x80108b00"
    ));
}

#[test]
fn stateful_engine_should_fail_when_session_request_version_mismatch() {
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::VersionMismatchOnStart,
        Box::new(super::StubSessionRequestTransport),
    );
    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should return failure result");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed {
            reported_rp_version,
            application_reason,
            ..
        } if reported_rp_version.as_deref() == Some("9.0")
            && application_reason.as_deref() == Some("0x80108bff")
    ));
}

#[test]
fn stateful_engine_should_fail_when_session_request_nonce_invalid() {
    let mut engine = StatefulControlSessionEngine::with_transport(
        ControlSessionMode::InvalidNonceOnStart,
        Box::new(super::StubSessionRequestTransport),
    );
    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should return failure result");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed { .. }
    ));
}

struct RecordingFakeTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    response: String,
}

impl SessionRequestTransport for RecordingFakeTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut guard = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        guard.push(request.clone());
        Ok(self.response.clone())
    }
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
        .starts_with("GET /sie/ps5/rp/sess/init HTTP/1.1\r\n"));
}

struct SequencedFakeTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    responses: Arc<Mutex<Vec<String>>>,
}

impl SessionRequestTransport for SequencedFakeTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut responses = self
            .responses
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        if responses.is_empty() {
            return Err(super::ControlProtocolError::Unavailable);
        }
        Ok(responses.remove(0))
    }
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

struct SequencedResultTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    responses: Arc<Mutex<Vec<Result<String, ControlProtocolError>>>>,
}

impl SessionRequestTransport for SequencedResultTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut responses = self
            .responses
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        if responses.is_empty() {
            return Err(super::ControlProtocolError::Unavailable);
        }
        responses.remove(0)
    }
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

struct SequencedControlTransport {
    observed: Arc<Mutex<Vec<ControlChannelHandshakeRequest>>>,
    outcomes: Arc<Mutex<Vec<Result<ControlChannelHandshakeOutcome, ControlProtocolError>>>>,
}

impl ControlChannelTransport for SequencedControlTransport {
    fn handshake(
        &self,
        request: &ControlChannelHandshakeRequest,
    ) -> Result<ControlChannelHandshakeOutcome, ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut outcomes = self
            .outcomes
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        if outcomes.is_empty() {
            return Err(ControlProtocolError::Unavailable);
        }
        outcomes.remove(0)
    }
}

struct SequencedControlSignalSource {
    signals: Arc<Mutex<Vec<Option<ControlSignal>>>>,
    polls: Arc<Mutex<u32>>,
}

impl ControlSignalSource for SequencedControlSignalSource {
    fn poll_signal(&mut self) -> Result<Option<ControlSignal>, ControlProtocolError> {
        let mut polls = self
            .polls
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        *polls = polls.saturating_add(1);
        drop(polls);

        let mut guard = self
            .signals
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        if guard.is_empty() {
            return Ok(None);
        }
        Ok(guard.remove(0))
    }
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

#[test]
fn with_tcp_transports_should_support_injected_transports_for_start_flow() {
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
    let mut engine = StatefulControlSessionEngine::with_tcp_transports_for_test(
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
}

#[test]
fn stateful_engine_should_enter_interrupted_from_ready() {
    let mut engine = StatefulControlSessionEngine::new();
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
    let mut engine = StatefulControlSessionEngine::new();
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
    let mut engine = StatefulControlSessionEngine::new();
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
    let mut engine = StatefulControlSessionEngine::new();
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
fn apply_signal_authenticated_should_move_awaiting_pin_to_ready() {
    let mut engine = StatefulControlSessionEngine::new();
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
    let mut engine = StatefulControlSessionEngine::new();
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
        Box::new(super::StubSessionRequestTransport),
        Box::new(super::StubControlChannelTransport),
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
