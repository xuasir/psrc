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
            psengine_ctrl::ControlSessionCommand::Configure(_)
            | psengine_ctrl::ControlSessionCommand::SendControl(_) => {
                Err(psengine_ctrl::ControlProtocolError::Unavailable)
            }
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
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        self.repository
            .persist_registration_record(host_id, record)
            .map(|_| record.clone())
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
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        let mut guard = self.calls.lock().map_err(|_| SessionError::Unavailable)?;
        guard.push((host_id.to_string(), record.clone()));
        Ok(record.clone())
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

mod adapter;
mod control;
mod control_features;
mod integration;
mod media;
mod registration;

fn preparation_input() -> psengine_registry::HostPreparationInput {
    psengine_registry::HostPreparationInput {
        profile: Some(psengine_registry::RegistrationProtocolProfile::Ps5V1),
        confirmations: psengine_registry::HostPreparationConfirmations {
            remote_play_enabled: true,
            account_matches: true,
            pairing_screen_open: true,
            console_ready: true,
        },
        ..Default::default()
    }
}
