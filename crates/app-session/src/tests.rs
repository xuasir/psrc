use super::{
    HostValidatingSessionAdapter, NoopRegistrationRecordSink, RegistrationRecordSink,
    SessionAdapter, SessionError, SessionHostResolver, SessionService, StubSessionAdapter,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

struct TestRegistrationEngine;

impl psengine_registry::RegistrationEngine for TestRegistrationEngine {
    fn execute(
        &self,
        command: psengine_registry::RegistrationCommand,
    ) -> Result<
        psengine_registry::RegistrationExecutionResult,
        psengine_registry::RegistrationProtocolError,
    > {
        match command {
            psengine_registry::RegistrationCommand::Prepare { draft } => {
                Ok(psengine_registry::RegistrationExecutionResult::Prepared(
                    psengine_registry::RegistrationPreparedPlan {
                        plan_id: "plan-test-1".to_string(),
                        phase: app_core::RegistrationPhase::Preparing,
                        host_id: draft.host_id,
                        lan_prepare: psengine_registry::LanPreparedRequest {
                            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                            request_header: "POST /sie/ps5/rp/sess/rgst HTTP/1.1".to_string(),
                            inner_header: "Client-Type: Windows".to_string(),
                            payload_bytes: Vec::new(),
                            encrypted_payload_bytes: Vec::new(),
                            platform_metadata: psengine_registry::LanPlatformMetadata {
                                client_type: "vr".to_string(),
                                rp_version: Some("10.0".to_string()),
                                regist_key_header: "PS5-RegistKey".to_string(),
                                mac_header: "PS5-Mac".to_string(),
                                nickname_header: "PS5-Nickname".to_string(),
                            },
                            ambassador_hex: "amb-test".to_string(),
                            encryption_placeholder: psengine_registry::LanEncryptionPlaceholder {
                                scheme: "rpcrypt-placeholder".to_string(),
                                counter: 0,
                                nonce_hex: String::new(),
                                tag_hex: String::new(),
                                note: "test".to_string(),
                            },
                        },
                        next_command_hint: "SubmitPin".to_string(),
                        message: "Engine prepared registration plan".to_string(),
                        prepared_at: "2026-03-27T12:00:00Z".to_string(),
                    },
                ))
            }
            _ => Err(psengine_registry::RegistrationProtocolError::InvalidPhase(
                "unsupported in tests".to_string(),
            )),
        }
    }
}

struct BrokenRegistrationEngine;

impl psengine_registry::RegistrationEngine for BrokenRegistrationEngine {
    fn execute(
        &self,
        _command: psengine_registry::RegistrationCommand,
    ) -> Result<
        psengine_registry::RegistrationExecutionResult,
        psengine_registry::RegistrationProtocolError,
    > {
        Err(psengine_registry::RegistrationProtocolError::Unavailable)
    }
}

struct RejectedRegistrationEngine;

impl psengine_registry::RegistrationEngine for RejectedRegistrationEngine {
    fn execute(
        &self,
        _command: psengine_registry::RegistrationCommand,
    ) -> Result<
        psengine_registry::RegistrationExecutionResult,
        psengine_registry::RegistrationProtocolError,
    > {
        Err(
            psengine_registry::RegistrationProtocolError::TransportRejected {
                status_code: 403,
                application_reason: Some("0x80108bff".to_string()),
                message: "host rejected registration".to_string(),
            },
        )
    }
}

struct FailingControlEngine;

impl psengine_ctrl::ControlSessionEngine for FailingControlEngine {
    fn execute(
        &mut self,
        command: psengine_ctrl::ControlSessionCommand,
    ) -> Result<psengine_ctrl::ControlSessionExecutionResult, psengine_ctrl::ControlProtocolError>
    {
        match command {
            psengine_ctrl::ControlSessionCommand::Start(request) => {
                Ok(psengine_ctrl::ControlSessionExecutionResult::Failed {
                    host_id: Some(request.launch_request.host_id),
                    at: "2026-03-27T12:05:00Z".to_string(),
                    message: "Control engine test failure".to_string(),
                    reported_rp_version: Some("9.0".to_string()),
                    application_reason: Some("0x80108bff".to_string()),
                })
            }
            _ => Ok(psengine_ctrl::ControlSessionExecutionResult::Disconnected {
                host_id: None,
                at: "2026-03-27T12:05:00Z".to_string(),
                message: "Control engine disconnected".to_string(),
            }),
        }
    }
}

struct ResumableControlEngine {
    host_id: Option<String>,
    interrupted: bool,
}

impl psengine_ctrl::ControlSessionEngine for ResumableControlEngine {
    fn execute(
        &mut self,
        command: psengine_ctrl::ControlSessionCommand,
    ) -> Result<psengine_ctrl::ControlSessionExecutionResult, psengine_ctrl::ControlProtocolError>
    {
        match command {
            psengine_ctrl::ControlSessionCommand::Start(request) => {
                self.host_id = Some(request.launch_request.host_id.clone());
                self.interrupted = false;
                Ok(psengine_ctrl::ControlSessionExecutionResult::Ready {
                    host_id: request.launch_request.host_id,
                    at: "2026-03-28T00:00:00Z".to_string(),
                    message: "Control session authenticated and ready".to_string(),
                })
            }
            psengine_ctrl::ControlSessionCommand::ReportTransportInterruption { reason } => {
                let host_id = self.host_id.clone().ok_or_else(|| {
                    psengine_ctrl::ControlProtocolError::InvalidPhase(
                        "control session is not active".to_string(),
                    )
                })?;
                self.interrupted = true;
                Ok(psengine_ctrl::ControlSessionExecutionResult::Interrupted {
                    host_id,
                    at: "2026-03-28T00:01:00Z".to_string(),
                    message: format!("Control transport interrupted: {reason}"),
                    reported_rp_version: Some("10.0".to_string()),
                    application_reason: None,
                    interruption_reason: Some(reason),
                    resume_attempt: 0,
                    resume_attempt_limit: 3,
                })
            }
            psengine_ctrl::ControlSessionCommand::Resume => {
                let host_id = self.host_id.clone().ok_or_else(|| {
                    psengine_ctrl::ControlProtocolError::InvalidPhase(
                        "control session is not interrupted".to_string(),
                    )
                })?;
                if !self.interrupted {
                    return Err(psengine_ctrl::ControlProtocolError::InvalidPhase(
                        "control session is not interrupted".to_string(),
                    ));
                }
                self.interrupted = false;
                Ok(
                    psengine_ctrl::ControlSessionExecutionResult::AwaitingLoginPin {
                        host_id,
                        at: "2026-03-28T00:02:00Z".to_string(),
                        message: "Control session requested login PIN".to_string(),
                        pin_incorrect: false,
                        reported_rp_version: Some("10.0".to_string()),
                        application_reason: None,
                    },
                )
            }
            psengine_ctrl::ControlSessionCommand::SubmitLoginPin { .. } => {
                let host_id = self.host_id.clone().ok_or_else(|| {
                    psengine_ctrl::ControlProtocolError::InvalidPhase(
                        "control session is not waiting for login PIN".to_string(),
                    )
                })?;
                Ok(psengine_ctrl::ControlSessionExecutionResult::Ready {
                    host_id,
                    at: "2026-03-28T00:03:00Z".to_string(),
                    message: "Control session authenticated and ready".to_string(),
                })
            }
            psengine_ctrl::ControlSessionCommand::ApplySignal { .. } => {
                let host_id = self
                    .host_id
                    .clone()
                    .unwrap_or_else(|| "host-resume".to_string());
                Ok(
                    psengine_ctrl::ControlSessionExecutionResult::AwaitingLoginPin {
                        host_id,
                        at: "2026-03-28T00:04:00Z".to_string(),
                        message: "Control session requested login PIN".to_string(),
                        pin_incorrect: false,
                        reported_rp_version: Some("10.0".to_string()),
                        application_reason: None,
                    },
                )
            }
            psengine_ctrl::ControlSessionCommand::PollControlSignal => {
                let host_id = self.host_id.clone();
                Ok(psengine_ctrl::ControlSessionExecutionResult::Noop {
                    host_id,
                    at: "2026-03-28T00:04:30Z".to_string(),
                    message: "Control signal source has no pending signal".to_string(),
                })
            }
            psengine_ctrl::ControlSessionCommand::Disconnect
            | psengine_ctrl::ControlSessionCommand::CancelPending => {
                self.host_id = None;
                self.interrupted = false;
                Ok(psengine_ctrl::ControlSessionExecutionResult::Disconnected {
                    host_id: None,
                    at: "2026-03-28T00:05:00Z".to_string(),
                    message: "Control session disconnected".to_string(),
                })
            }
        }
    }
}

struct TestHostResolver {
    hosts: HashMap<String, app_core::HostDetail>,
}

struct RepositoryBackedTestResolver {
    repository: Arc<dyn app_hosts::HostRepository>,
}

impl SessionHostResolver for RepositoryBackedTestResolver {
    fn resolve_host(&self, host_id: &str) -> Result<app_core::HostDetail, SessionError> {
        self.repository
            .get_host_by_id(host_id)
            .map_err(|error| match error {
                app_hosts::HostRepoError::NotFound(host_id) => SessionError::HostNotFound(host_id),
                app_hosts::HostRepoError::InvalidDraft(message) => {
                    SessionError::InvalidOperation(message)
                }
                app_hosts::HostRepoError::Unavailable => SessionError::Unavailable,
            })
    }
}

struct RepositoryBackedTestSink {
    repository: Arc<dyn app_hosts::HostRepository>,
}

impl RegistrationRecordSink for RepositoryBackedTestSink {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), SessionError> {
        self.repository
            .persist_registration_record(host_id, record)
            .map_err(|error| match error {
                app_hosts::HostRepoError::NotFound(host_id) => SessionError::HostNotFound(host_id),
                app_hosts::HostRepoError::InvalidDraft(message) => {
                    SessionError::InvalidOperation(message)
                }
                app_hosts::HostRepoError::Unavailable => SessionError::Unavailable,
            })
    }
}

#[derive(Default)]
struct RecordingSink {
    calls: Arc<Mutex<Vec<(String, app_core::HostRegistrationRecord)>>>,
}

impl RegistrationRecordSink for RecordingSink {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), SessionError> {
        let mut guard = self.calls.lock().map_err(|_| SessionError::Unavailable)?;
        guard.push((host_id.to_string(), record.clone()));
        Ok(())
    }
}

impl TestHostResolver {
    fn with_hosts(hosts: Vec<app_core::HostDetail>) -> Self {
        let hosts = hosts
            .into_iter()
            .map(|host| (host.id.clone(), host))
            .collect::<HashMap<_, _>>();
        Self { hosts }
    }
}

impl SessionHostResolver for TestHostResolver {
    fn resolve_host(&self, host_id: &str) -> Result<app_core::HostDetail, SessionError> {
        self.hosts
            .get(host_id)
            .cloned()
            .ok_or_else(|| SessionError::HostNotFound(host_id.to_string()))
    }
}

fn host_detail(
    id: &str,
    kind: app_core::HostKind,
    address: Option<&str>,
    capabilities: Vec<app_core::HostCapability>,
    registered_at: Option<&str>,
) -> app_core::HostDetail {
    app_core::HostDetail {
        id: id.to_string(),
        name: format!("host-{id}"),
        address: address.map(|value| value.to_string()),
        kind,
        platform: app_core::HostPlatform::Unknown,
        state: app_core::HostConnectionState::Ready,
        capabilities,
        labels: Vec::new(),
        registered_at: registered_at.map(|value| value.to_string()),
        registration_record: None,
        discovery: None,
        last_connected_at: None,
        last_seen_at: None,
        note: None,
    }
}

#[test]
fn select_host_should_update_pending_host() {
    let mut service = SessionService::new(StubSessionAdapter);
    let result = service.select_host(Some("host-a".to_string()));
    assert!(result.accepted);
    assert_eq!(result.snapshot.pending_host_id.as_deref(), Some("host-a"));
}

#[test]
fn start_registration_should_switch_phase_and_target() {
    let mut service = SessionService::new(StubSessionAdapter);
    let result = service
        .start_registration("host-b".to_string())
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
        .start_registration("host-plan".to_string())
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
        .start_registration("host-plan".to_string())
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
        .start_registration("host-z".to_string())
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
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
    );
    let start = service
        .start_registration("host-flow".to_string())
        .expect("start should pass");
    assert_eq!(
        start.snapshot.registration.phase,
        app_core::RegistrationPhase::AwaitingPin
    );

    let pin = service
        .submit_registration_pin("1234".to_string())
        .expect("submit pin should pass");
    assert_eq!(
        pin.snapshot.registration.phase,
        app_core::RegistrationPhase::SubmittingCredentials
    );
    assert_eq!(pin.snapshot.phase, app_core::SessionPhase::Registering);

    let credentials = service
        .submit_registration_credentials("cred".to_string())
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
    let launch = finalized
        .launch_request
        .expect("finalize should expose launch request");
    assert_eq!(launch.host_id, "host-flow");
    assert_eq!(launch.host_address, "127.0.0.1");
    assert_eq!(launch.credentials.rp_key_type, 5);
}

#[test]
fn finalize_registration_should_persist_record_via_sink() {
    let sink_calls = Arc::new(Mutex::new(Vec::new()));
    let sink = RecordingSink {
        calls: Arc::clone(&sink_calls),
    };
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
        Box::new(sink),
    );
    service
        .start_registration("host-persist".to_string())
        .expect("start should pass");
    service
        .submit_registration_pin("1234".to_string())
        .expect("pin should pass");
    service
        .submit_registration_credentials("cred".to_string())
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
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
    );
    let error = service
        .submit_registration_pin("1234".to_string())
        .expect_err("submit pin before prepare should fail");
    assert!(matches!(error, SessionError::InvalidOperation(_)));
}

#[test]
fn cancel_registration_should_use_engine_cancellation_flow() {
    let mut service = SessionService::new_with_registration_engine(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
    );
    service
        .start_registration("host-cancel".to_string())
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
fn connect_and_disconnect_should_update_session_targets() {
    let mut service = SessionService::new(StubSessionAdapter);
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

    let ready = service
        .submit_control_login_pin("1234".to_string())
        .expect("control login pin should be accepted");
    assert_eq!(ready.snapshot.phase, app_core::SessionPhase::Streaming);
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
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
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
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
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
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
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
        .apply_control_signal(super::ControlSignalInput::Authenticated)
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
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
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
        Some("Control signal source has no pending signal")
    );
}

#[test]
fn cancel_registration_should_switch_registration_snapshot() {
    let mut service = SessionService::new(StubSessionAdapter);
    service
        .start_registration("host-reg".to_string())
        .expect("registration should start");

    let result = service.cancel_registration();

    assert_eq!(result.snapshot.phase, app_core::SessionPhase::Idle);
    assert_eq!(
        result.snapshot.registration.phase,
        app_core::RegistrationPhase::Cancelled
    );
    assert_eq!(result.snapshot.registration.host_id, None);
}

#[test]
fn host_validating_adapter_should_reject_empty_host_id() {
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![]));
    let registration_error = adapter
        .validate_registration_target(" ")
        .expect_err("empty registration host id should fail");
    let connection_error = adapter
        .validate_connection_target(" ")
        .expect_err("empty connection host id should fail");

    assert!(matches!(
        registration_error,
        SessionError::InvalidOperation(message) if message.contains("registration host id is required")
    ));
    assert!(matches!(
        connection_error,
        SessionError::InvalidOperation(message) if message.contains("connection host id is required")
    ));
}

#[test]
fn host_validating_adapter_should_reject_missing_host() {
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![]));
    let error = adapter
        .validate_registration_target("missing-host")
        .expect_err("missing host should fail");
    assert!(matches!(error, SessionError::HostNotFound(host_id) if host_id == "missing-host"));
}

#[test]
fn host_validating_adapter_should_reject_manual_host_without_address_for_registration() {
    let manual = host_detail(
        "manual-no-address",
        app_core::HostKind::Manual,
        None,
        vec![app_core::HostCapability::Registration],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![manual]));
    let error = adapter
        .validate_registration_target("manual-no-address")
        .expect_err("manual host without address should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("manual host requires a valid address")
    ));
}

#[test]
fn host_validating_adapter_should_reject_already_registered_host() {
    let registered = host_detail(
        "registered-host",
        app_core::HostKind::Registered,
        Some("192.168.0.15"),
        vec![app_core::HostCapability::Registration],
        Some("2026-03-27T00:00:00Z"),
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![registered]));
    let error = adapter
        .validate_registration_target("registered-host")
        .expect_err("registered host should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("already registered")
    ));
}

#[test]
fn host_validating_adapter_should_reject_unregistrable_host() {
    let discovered = host_detail(
        "discovered-no-registration",
        app_core::HostKind::Discovered,
        Some("192.168.0.20"),
        vec![app_core::HostCapability::Streaming],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![discovered]));
    let error = adapter
        .validate_registration_target("discovered-no-registration")
        .expect_err("host without registration capability should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("does not support registration")
    ));
}

#[test]
fn host_validating_adapter_should_accept_registrable_host() {
    let discovered = host_detail(
        "discovered-registration",
        app_core::HostKind::Discovered,
        Some("192.168.0.21"),
        vec![app_core::HostCapability::Registration],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![discovered]));
    adapter
        .validate_registration_target("discovered-registration")
        .expect("registrable host should pass");
}

#[test]
fn host_validating_adapter_should_enforce_connection_requirements() {
    let no_address = host_detail(
        "no-address",
        app_core::HostKind::Discovered,
        None,
        vec![app_core::HostCapability::Streaming],
        None,
    );
    let no_streaming = host_detail(
        "no-streaming",
        app_core::HostKind::Discovered,
        Some("10.0.0.2"),
        vec![app_core::HostCapability::Registration],
        None,
    );
    let connectable = host_detail(
        "connectable",
        app_core::HostKind::Registered,
        Some("10.0.0.3"),
        vec![app_core::HostCapability::Streaming],
        Some("2026-03-27T00:00:00Z"),
    );

    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![
        no_address,
        no_streaming,
        connectable,
    ]));

    let no_address_error = adapter
        .validate_connection_target("no-address")
        .expect_err("connection without address should fail");
    assert!(matches!(
        no_address_error,
        SessionError::InvalidOperation(message) if message.contains("requires a valid address")
    ));

    let no_streaming_error = adapter
        .validate_connection_target("no-streaming")
        .expect_err("connection without streaming capability should fail");
    assert!(matches!(
        no_streaming_error,
        SessionError::InvalidOperation(message) if message.contains("does not support streaming")
    ));

    adapter
        .validate_connection_target("connectable")
        .expect("connectable host should pass");
}

#[test]
fn discovery_to_registration_should_persist_back_into_host_repository() {
    let repository: Arc<dyn app_hosts::HostRepository> =
        Arc::new(app_hosts::InMemoryHostRepository::seeded());
    repository
        .upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
            id: "ps5-new-discovered".to_string(),
            name: "PS5 New Discovered".to_string(),
            address: "192.168.50.66".to_string(),
            platform: app_core::HostPlatform::Ps5,
            state: app_core::HostConnectionState::Standby,
            capabilities: vec![
                app_core::HostCapability::LocalNetwork,
                app_core::HostCapability::Registration,
            ],
            labels: vec![
                "lan".to_string(),
                "ddp".to_string(),
                "proto:00030010".to_string(),
                "confidence:90".to_string(),
            ],
            note: Some("discovered by integration test".to_string()),
            seen_at: "2026-03-30T12:30:00Z".to_string(),
        }])
        .expect("discovered host should be inserted");

    let adapter = HostValidatingSessionAdapter::new(RepositoryBackedTestResolver {
        repository: Arc::clone(&repository),
    });
    let mut service = SessionService::new_with_dependencies(
        adapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
        Box::new(RepositoryBackedTestSink {
            repository: Arc::clone(&repository),
        }),
    );

    service
        .start_registration("ps5-new-discovered".to_string())
        .expect("start registration should pass");
    service
        .submit_registration_pin("1234".to_string())
        .expect("pin should pass");
    service
        .submit_registration_credentials("cred".to_string())
        .expect("credentials should pass");
    let finalized = service
        .finalize_registration()
        .expect("finalize registration should pass");
    assert_eq!(
        finalized.snapshot.registration.phase,
        app_core::RegistrationPhase::Completed
    );

    let updated = repository
        .get_host_by_id("ps5-new-discovered")
        .expect("host should exist after finalize");
    assert_eq!(updated.kind, app_core::HostKind::Registered);
    assert!(updated.registration_record.is_some());
    assert!(updated
        .capabilities
        .iter()
        .any(|cap| cap == &app_core::HostCapability::Streaming));
}
