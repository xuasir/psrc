use super::*;

#[test]
fn real_control_ready_waits_for_media_and_disconnect_clears_readiness() {
    struct ReadyEngine;
    impl psengine_ctrl::ControlSessionEngine for ReadyEngine {
        fn execute(
            &mut self,
            command: psengine_ctrl::ControlSessionCommand,
        ) -> Result<psengine_ctrl::ControlSessionExecutionResult, psengine_ctrl::ControlProtocolError>
        {
            Ok(match command {
                psengine_ctrl::ControlSessionCommand::Start(request) => {
                    psengine_ctrl::ControlSessionExecutionResult::ControlReady {
                        host_id: request.launch_request.host_id,
                        at: "2026-12-04T00:00:00Z".into(),
                        message: "控制通道已认证，等待媒体建连".into(),
                        session_id: "ABCDEFGHIJKLMNOPQRSTUVWX".into(),
                        server_type: Some(2),
                        prohibited: false,
                        context: psengine_ctrl::ControlProtocolState::new(
                            app_core::RemotePlayProtocolProfile::Ps5V1,
                            psengine_ctrl::ControlSessionOptions::default(),
                            Some(2),
                            false,
                        )
                        .context()
                        .clone(),
                    }
                }
                _ => psengine_ctrl::ControlSessionExecutionResult::Disconnected {
                    host_id: None,
                    at: "2026-12-04T00:00:00Z".into(),
                    message: "已断开".into(),
                },
            })
        }
    }
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(ReadyEngine),
        Box::new(NoopRegistrationRecordSink),
    );
    let connected = service.connect("console".into()).unwrap();
    assert_eq!(
        connected.snapshot.phase,
        app_core::SessionPhase::Authenticating
    );
    assert!(connected.snapshot.control_ready);
    assert_eq!(
        connected.snapshot.message.as_deref(),
        Some("控制通道已认证，等待媒体建连")
    );
    let disconnected = service.disconnect();
    assert_eq!(disconnected.snapshot.phase, app_core::SessionPhase::Idle);
    assert!(!disconnected.snapshot.control_ready);
}

#[test]
fn select_host_should_update_pending_host() {
    let mut service = SessionService::new(StubSessionAdapter);
    let result = service.select_host(Some("host-a".to_string()));
    assert!(result.accepted);
    assert_eq!(result.snapshot.pending_host_id.as_deref(), Some("host-a"));
}

#[test]
fn connect_and_disconnect_should_update_session_targets() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(NoopRegistrationRecordSink),
    );
    let connect = service
        .connect("host-c".to_string())
        .expect("connect should be accepted");
    assert_eq!(
        connect.snapshot.phase,
        app_core::SessionPhase::Authenticating
    );
    assert_eq!(connect.snapshot.active_host_id.as_deref(), Some("host-c"));
    let connect_message = connect
        .snapshot
        .message
        .as_deref()
        .expect("connect message should exist");
    assert!(connect_message.starts_with("Control session requested login PIN"));
    assert_eq!(service.pending_console_login_pin(), Some(false));

    let ready = service
        .submit_control_login_pin("1234".to_string())
        .expect("control login pin should be accepted");
    assert_eq!(ready.snapshot.phase, app_core::SessionPhase::Streaming);
    assert_eq!(service.pending_console_login_pin(), None);
    assert_eq!(
        ready.snapshot.message.as_deref(),
        Some("Control session authenticated and ready")
    );

    let disconnect = service.disconnect();
    assert_eq!(disconnect.snapshot.phase, app_core::SessionPhase::Idle);
    assert_eq!(disconnect.snapshot.active_host_id, None);
    assert_eq!(disconnect.snapshot.pending_host_id, None);
    assert_eq!(disconnect.snapshot.registration_host_id, None);
    assert_eq!(
        disconnect.snapshot.registration.phase,
        app_core::RegistrationPhase::Idle
    );
}

#[test]
fn connect_should_surface_control_engine_failure_path() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(FailingControlEngine),
        Box::new(NoopRegistrationRecordSink),
    );

    let result = service
        .connect("host-connect-fail".to_string())
        .expect("connect should return a domain result");

    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Error);
    assert_eq!(
        result.snapshot.active_host_id.as_deref(),
        Some("host-connect-fail")
    );
    assert_eq!(
        result.snapshot.message.as_deref(),
        Some("Control engine test failure (rpVersion=9.0, appReason=0x80108bff)")
    );
}

#[test]
fn report_transport_interruption_and_resume_should_update_session_phase() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(ResumableControlEngine {
            host_id: None,
            interrupted: false,
        }),
        Box::new(NoopRegistrationRecordSink),
    );

    let connected = service
        .connect("host-resume".to_string())
        .expect("connect should succeed");
    assert_eq!(connected.snapshot.phase, app_core::SessionPhase::Streaming);

    let interrupted = service
        .report_transport_interruption("network blip".to_string())
        .expect("report interruption should succeed");
    assert_eq!(interrupted.snapshot.phase, app_core::SessionPhase::Error);
    assert!(interrupted.snapshot.recovery.interrupted);
    assert_eq!(interrupted.snapshot.recovery.resume_attempt, 0);
    assert_eq!(interrupted.snapshot.recovery.resume_attempt_limit, 3);
    assert_eq!(
        interrupted.snapshot.recovery.interruption_reason.as_deref(),
        Some("network blip")
    );
    assert!(interrupted
        .snapshot
        .message
        .as_deref()
        .unwrap_or_default()
        .contains("interrupted"));

    let resumed = service.resume().expect("resume should succeed");
    assert_eq!(
        resumed.snapshot.phase,
        app_core::SessionPhase::Authenticating
    );
    assert!(!resumed.snapshot.recovery.interrupted);
    assert_eq!(resumed.snapshot.recovery.resume_attempt, 0);
    assert_eq!(resumed.snapshot.recovery.interruption_reason, None);
    assert!(resumed
        .snapshot
        .message
        .as_deref()
        .unwrap_or_default()
        .contains("login PIN"));
}

#[test]
fn apply_control_signal_authenticated_should_transition_to_streaming() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(NoopRegistrationRecordSink),
    );

    let connected = service
        .connect("host-signal".to_string())
        .expect("connect should succeed");
    assert_eq!(
        connected.snapshot.phase,
        app_core::SessionPhase::Authenticating
    );

    let result = service
        .apply_control_signal(crate::ControlSignalInput::Authenticated)
        .expect("apply signal should succeed");
    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Streaming);
    assert_eq!(
        result.snapshot.message.as_deref(),
        Some("Control session authenticated by control signal")
    );
}

#[test]
fn poll_control_signal_noop_should_not_change_phase() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(ResumableControlEngine {
            host_id: None,
            interrupted: false,
        }),
        Box::new(NoopRegistrationRecordSink),
    );
    let connected = service
        .connect("host-poll-noop".to_string())
        .expect("connect should succeed");
    assert_eq!(connected.snapshot.phase, app_core::SessionPhase::Streaming);

    let polled = service
        .poll_control_signal()
        .expect("poll control signal should succeed");
    assert_eq!(polled.snapshot.phase, app_core::SessionPhase::Streaming);
    assert_eq!(
        polled.snapshot.message.as_deref(),
        connected.snapshot.message.as_deref()
    );
}
