use super::*;

#[test]
fn start_registration_should_switch_phase_and_target() {
    let mut service = SessionService::new(StubSessionAdapter);
    let result = service
        .start_registration_with_input("host-b".to_string(), preparation_input())
        .expect("registration should be accepted");
    assert!(result.accepted);
    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Registering);
    assert_eq!(
        result.snapshot.registration_host_id.as_deref(),
        Some("host-b")
    );
    assert_eq!(
        result.snapshot.registration.phase,
        app_core::RegistrationPhase::AwaitingPin
    );
    assert_eq!(
        result.snapshot.registration.host_id.as_deref(),
        Some("host-b")
    );
}

#[test]
fn start_registration_should_consume_prepared_plan_from_engine() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(TestRegistrationEngine),
    );
    let result = service
        .start_registration_with_input("host-plan".to_string(), preparation_input())
        .expect("registration should be accepted");

    let message = result
        .snapshot
        .registration
        .message
        .expect("registration message should exist");
    assert!(message.contains("Engine prepared registration plan"));
    assert!(message.contains("planId=plan-test-1"));
    assert!(message.contains("next=SubmitPin"));
    assert_eq!(
        result.snapshot.registration.phase,
        app_core::RegistrationPhase::AwaitingPin
    );
}

#[test]
fn start_registration_should_map_engine_unavailable_error() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(BrokenRegistrationEngine),
    );
    let error = service
        .start_registration_with_input("host-plan".to_string(), preparation_input())
        .expect_err("registration should fail");
    assert!(matches!(error, SessionError::Unavailable));
}

#[test]
fn start_registration_should_map_transport_rejected_error() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(RejectedRegistrationEngine),
    );
    let error = service
        .start_registration_with_input("host-z".to_string(), preparation_input())
        .expect_err("registration should fail");
    match error {
        SessionError::RegistrationRejected {
            status_code,
            application_reason,
            message,
        } => {
            assert_eq!(status_code, 403);
            assert_eq!(application_reason.as_deref(), Some("0x80108bff"));
            assert!(message.contains("host rejected registration"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn registration_commands_should_follow_stateful_engine_flow() {
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(NoopRegistrationRecordSink),
    );
    let start = service
        .start_registration_with_input("host-flow".to_string(), preparation_input())
        .expect("start should pass");
    assert_eq!(
        start.snapshot.registration.phase,
        app_core::RegistrationPhase::AwaitingPin
    );

    let pin = service
        .submit_registration_pin("00123456".to_string())
        .expect("submit pin should pass");
    assert_eq!(
        pin.snapshot.registration.phase,
        app_core::RegistrationPhase::SubmittingCredentials
    );
    assert_eq!(pin.snapshot.phase, app_core::SessionPhase::Registering);

    let credentials = service
        .submit_registration_credentials("AQIDBAUGBwg=".to_string())
        .expect("submit credentials should pass");
    assert_eq!(
        credentials.snapshot.registration.phase,
        app_core::RegistrationPhase::Finalizing
    );

    let finalized = service
        .finalize_registration()
        .expect("finalize should pass");
    assert_eq!(
        finalized.snapshot.registration.phase,
        app_core::RegistrationPhase::Completed
    );
    assert_eq!(finalized.snapshot.phase, app_core::SessionPhase::Idle);
    let record = finalized
        .registration_record
        .expect("finalize should expose registration record");
    assert_eq!(record.rp_key_type, 5);
    assert_eq!(record.server_mac.len(), 12);
    assert!(finalized.launch_request.is_none());
    assert!(record.rp_key.is_empty());
    assert!(record.rp_regist_key.is_empty());
}

#[test]
fn finalize_registration_should_persist_record_via_sink() {
    let sink_calls = Arc::new(Mutex::new(Vec::new()));
    let sink = RecordingSink {
        calls: Arc::clone(&sink_calls),
    };
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(sink),
    );
    service
        .start_registration_with_input("host-persist".to_string(), preparation_input())
        .expect("start should pass");
    service
        .submit_registration_pin("00123456".to_string())
        .expect("pin should pass");
    service
        .submit_registration_credentials("AQIDBAUGBwg=".to_string())
        .expect("credential should pass");
    service
        .finalize_registration()
        .expect("finalize should pass");

    let calls = sink_calls.lock().expect("sink lock should succeed");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "host-persist");
    assert_eq!(calls[0].1.rp_key_type, 5);
}

#[test]
fn registration_commands_should_fail_if_out_of_order() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
    );
    let error = service
        .submit_registration_pin("00123456".to_string())
        .expect_err("submit pin before prepare should fail");
    assert!(matches!(error, SessionError::InvalidOperation(_)));
}

#[test]
fn cancel_registration_should_use_engine_cancellation_flow() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
    );
    service
        .start_registration_with_input("host-cancel".to_string(), preparation_input())
        .expect("start should pass");

    let result = service.cancel_registration();

    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Idle);
    assert_eq!(
        result.snapshot.registration.phase,
        app_core::RegistrationPhase::Cancelled
    );
    assert_eq!(result.snapshot.registration.host_id, None);
}

#[test]
fn cancel_registration_should_switch_registration_snapshot() {
    let mut service = SessionService::new(StubSessionAdapter);
    service
        .start_registration_with_input("host-reg".to_string(), preparation_input())
        .expect("registration should start");

    let result = service.cancel_registration();

    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Idle);
    assert_eq!(
        result.snapshot.registration.phase,
        app_core::RegistrationPhase::Cancelled
    );
    assert_eq!(result.snapshot.registration.host_id, None);
}
