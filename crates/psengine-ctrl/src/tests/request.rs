use super::*;

#[test]
fn build_session_request_should_follow_psengine_headers() {
    let output = build_session_request(&SessionRequestBuildInput {
        host: "192.168.50.28".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps5,
        rp_regist_key: "01112233".to_string(),
        rp_version: "1.0".to_string(),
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
        .contains("RP-Registkey: 01112233\r\n"));
    assert!(output.request_header_text.contains("Rp-Version: 1.0\r\n"));
}

#[test]
fn build_session_request_should_choose_ps4_legacy_path_for_8_or_9() {
    let ps4_v9 = build_session_request(&SessionRequestBuildInput {
        host: "host-a".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps4,
        rp_regist_key: "01234567".to_string(),
        rp_version: "9.0".to_string(),
    })
    .expect("build should pass");
    assert_eq!(ps4_v9.request_path, "/sce/rp/session");

    let ps4_v10 = build_session_request(&SessionRequestBuildInput {
        host: "host-a".to_string(),
        port: 9295,
        platform: app_core::HostPlatform::Ps4,
        rp_regist_key: "01234567".to_string(),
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
        Box::new(crate::StubSessionRequestTransport),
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
        Box::new(crate::StubSessionRequestTransport),
    );
    let result = engine
        .execute(ControlSessionCommand::Start(request()))
        .expect("start should return failure result");
    assert!(matches!(
        result,
        ControlSessionExecutionResult::Failed { .. }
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
