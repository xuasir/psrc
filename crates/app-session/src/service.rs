use crate::{
    ControlSignalInput, NoopRegistrationRecordSink, RegistrationRecordSink, SessionAdapter,
    SessionAdapterExt, SessionError,
};
use chrono::Utc;

pub struct SessionService<A: SessionAdapter> {
    adapter: A,
    registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
    control_engine: Box<dyn psengine_ctrl::ControlSessionEngine>,
    registration_sink: Box<dyn RegistrationRecordSink>,
    snapshot: app_core::SessionSnapshot,
    latest_registration_record: Option<app_core::HostRegistrationRecord>,
    latest_launch_request: Option<app_core::SessionLaunchRequest>,
}

impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    pub fn new(adapter: A) -> Self {
        Self::new_with_dependencies(
            adapter,
            Box::new(psengine_registry::StatefulRegistrationEngine::new()),
            Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
            Box::new(NoopRegistrationRecordSink),
        )
    }

    pub fn new_with_registration_engine(
        adapter: A,
        registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
    ) -> Self {
        Self::new_with_dependencies(
            adapter,
            registration_engine,
            Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
            Box::new(NoopRegistrationRecordSink),
        )
    }

    pub fn new_with_dependencies(
        adapter: A,
        registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
        control_engine: Box<dyn psengine_ctrl::ControlSessionEngine>,
        registration_sink: Box<dyn RegistrationRecordSink>,
    ) -> Self {
        Self {
            adapter,
            registration_engine,
            control_engine,
            registration_sink,
            snapshot: app_core::SessionSnapshot {
                phase: app_core::SessionPhase::Idle,
                active_host_id: None,
                pending_host_id: None,
                registration_host_id: None,
                registration: app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Idle,
                    host_id: None,
                    updated_at: Utc::now().to_rfc3339(),
                    message: Some("Registration flow idle".to_string()),
                },
                recovery: app_core::SessionRecoverySnapshot {
                    interrupted: false,
                    resume_attempt: 0,
                    resume_attempt_limit: 3,
                    interruption_reason: None,
                },
                updated_at: Utc::now().to_rfc3339(),
                message: Some("Session control plane ready".to_string()),
            },
            latest_registration_record: None,
            latest_launch_request: None,
        }
    }

    pub fn snapshot(&self) -> app_core::SessionSnapshot {
        self.snapshot.clone()
    }

    pub fn registration_snapshot(&self) -> app_core::RegistrationSnapshot {
        self.snapshot.registration.clone()
    }

    pub fn select_host(&mut self, host_id: Option<String>) -> app_core::SessionActionResult {
        self.snapshot.pending_host_id = host_id;
        self.snapshot.message = Some("Host selected for next control action".to_string());
        self.bump_updated_at();
        self.accepted()
    }

    pub fn start_registration(
        &mut self,
        host_id: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        self.adapter.validate_registration_target(&host_id)?;
        let host = self.adapter.resolve_registration_target(&host_id)?;
        let address = host.address.unwrap_or_default();
        let prepared = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Prepare {
                draft: psengine_registry::RegistrationRequestDraft {
                    host_id: host.id.clone(),
                    host_name: host.name,
                    address,
                    platform: host.platform,
                    mode: psengine_registry::RegistrationMode::LanPin,
                    psn_online_id: None,
                    psn_account_id: Some("QWNjb3VudElk".to_string()),
                    local_address: Some("10.0.2.15".to_string()),
                },
            })
            .map_err(Self::map_registration_error)?;
        self.snapshot.phase = app_core::SessionPhase::Registering;
        self.snapshot.registration_host_id = Some(host_id.clone());
        self.snapshot.pending_host_id = Some(host_id);
        let registration = Self::to_registration_snapshot(prepared);
        self.snapshot.registration = registration.clone();
        self.snapshot.message = registration.message.clone();
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn submit_registration_pin(
        &mut self,
        pin: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let result = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::SubmitPin { pin })
            .map_err(Self::map_registration_error)?;
        self.apply_registration_execution(result);
        Ok(self.accepted())
    }

    pub fn submit_registration_credentials(
        &mut self,
        payload: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let result = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::SubmitCredentials { payload })
            .map_err(Self::map_registration_error)?;
        self.apply_registration_execution(result);
        Ok(self.accepted())
    }

    pub fn finalize_registration(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let result = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Finalize)
            .map_err(Self::map_registration_error)?;
        self.apply_registration_execution(result);
        Ok(self.accepted())
    }

    pub fn cancel_registration(&mut self) -> app_core::SessionActionResult {
        match self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Cancel)
        {
            Ok(result) => {
                self.apply_registration_execution(result);
                self.accepted()
            }
            Err(error) => {
                self.snapshot.phase = app_core::SessionPhase::Error;
                self.snapshot.registration = app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Failed,
                    host_id: self.snapshot.registration.host_id.clone(),
                    updated_at: Utc::now().to_rfc3339(),
                    message: Some(format!("Registration cancel failed: {}", error)),
                };
                self.snapshot.message = self.snapshot.registration.message.clone();
                self.bump_updated_at();
                self.accepted()
            }
        }
    }

    pub fn connect(
        &mut self,
        host_id: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        self.adapter.validate_connection_target(&host_id)?;
        let host = self.adapter.resolve_connection_target(&host_id)?;
        let launch_request = if let Some(request) = self.latest_launch_request.as_ref() {
            if request.host_id == host.id {
                request.clone()
            } else {
                Self::build_launch_request_from_host(&host)?
            }
        } else {
            Self::build_launch_request_from_host(&host)?
        };
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Start(
                psengine_ctrl::ControlSessionStartRequest {
                    launch_request: launch_request.clone(),
                    host_name: host.name,
                },
            ))
            .map_err(Self::map_control_error)?;
        self.latest_launch_request = Some(launch_request);
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn submit_control_login_pin(
        &mut self,
        pin: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::SubmitLoginPin { pin })
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn report_transport_interruption(
        &mut self,
        reason: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::ReportTransportInterruption { reason })
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn apply_control_signal(
        &mut self,
        signal: ControlSignalInput,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let mapped = match signal {
            ControlSignalInput::LoginPinRequested { pin_incorrect } => {
                psengine_ctrl::ControlSignal::LoginPinRequested { pin_incorrect }
            }
            ControlSignalInput::Authenticated => psengine_ctrl::ControlSignal::Authenticated,
            ControlSignalInput::TransportInterrupted { reason } => {
                psengine_ctrl::ControlSignal::TransportInterrupted { reason }
            }
            ControlSignalInput::TransportRestored => {
                psengine_ctrl::ControlSignal::TransportRestored
            }
            ControlSignalInput::Disconnected { reason } => {
                psengine_ctrl::ControlSignal::Disconnected { reason }
            }
        };
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::ApplySignal { signal: mapped })
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn poll_control_signal(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::PollControlSignal)
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn resume(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Resume)
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn disconnect(&mut self) -> app_core::SessionActionResult {
        let _ = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Disconnect)
            .map(|execution| self.apply_control_execution(execution));
        self.snapshot.phase = app_core::SessionPhase::Idle;
        self.snapshot.active_host_id = None;
        self.snapshot.pending_host_id = None;
        self.snapshot.registration_host_id = None;
        self.latest_registration_record = None;
        self.latest_launch_request = None;
        self.snapshot.registration = app_core::RegistrationSnapshot {
            phase: app_core::RegistrationPhase::Idle,
            host_id: None,
            updated_at: Utc::now().to_rfc3339(),
            message: Some("Registration flow idle".to_string()),
        };
        self.snapshot.recovery = app_core::SessionRecoverySnapshot {
            interrupted: false,
            resume_attempt: 0,
            resume_attempt_limit: 3,
            interruption_reason: None,
        };
        self.snapshot.message = Some("Session disconnected".to_string());
        self.bump_updated_at();
        self.accepted()
    }

    pub fn registration_event(&self) -> app_core::RegistrationEvent {
        app_core::RegistrationEvent {
            registration: self.registration_snapshot(),
            session_phase: self.snapshot.phase.clone(),
        }
    }

    fn accepted(&self) -> app_core::SessionActionResult {
        app_core::SessionActionResult {
            accepted: true,
            snapshot: self.snapshot(),
            registration_record: self.latest_registration_record.clone(),
            launch_request: self.latest_launch_request.clone(),
        }
    }

    fn map_registration_error(error: psengine_registry::RegistrationProtocolError) -> SessionError {
        match error {
            psengine_registry::RegistrationProtocolError::InvalidInput(message)
            | psengine_registry::RegistrationProtocolError::InvalidPhase(message) => {
                SessionError::InvalidOperation(message)
            }
            psengine_registry::RegistrationProtocolError::TransportRejected {
                status_code,
                application_reason,
                message,
            } => SessionError::RegistrationRejected {
                status_code,
                application_reason,
                message,
            },
            psengine_registry::RegistrationProtocolError::Unavailable => SessionError::Unavailable,
        }
    }

    fn map_control_error(error: psengine_ctrl::ControlProtocolError) -> SessionError {
        match error {
            psengine_ctrl::ControlProtocolError::InvalidRequest(message)
            | psengine_ctrl::ControlProtocolError::InvalidPhase(message) => {
                SessionError::InvalidOperation(message)
            }
            psengine_ctrl::ControlProtocolError::Unavailable => SessionError::Unavailable,
        }
    }

    fn to_registration_snapshot(
        execution: psengine_registry::RegistrationExecutionResult,
    ) -> app_core::RegistrationSnapshot {
        match execution {
            psengine_registry::RegistrationExecutionResult::Prepared(plan) => {
                let phase = match plan.next_command_hint.as_str() {
                    "SubmitPin" => app_core::RegistrationPhase::AwaitingPin,
                    _ => plan.phase,
                };
                app_core::RegistrationSnapshot {
                    phase,
                    host_id: Some(plan.host_id),
                    updated_at: plan.prepared_at,
                    message: Some(format!(
                        "{} (planId={}, next={})",
                        plan.message, plan.plan_id, plan.next_command_hint
                    )),
                }
            }
            psengine_registry::RegistrationExecutionResult::Progressed(snapshot) => snapshot,
            psengine_registry::RegistrationExecutionResult::Completed(artifact) => {
                app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Completed,
                    host_id: Some(artifact.host_id),
                    updated_at: artifact.completed_at,
                    message: Some(format!(
                        "Registration completed by engine (keyType={}, serverMac={})",
                        artifact.rp_key_type, artifact.server_mac
                    )),
                }
            }
            psengine_registry::RegistrationExecutionResult::Cancelled(snapshot) => snapshot,
        }
    }

    fn apply_registration_execution(
        &mut self,
        execution: psengine_registry::RegistrationExecutionResult,
    ) {
        if let psengine_registry::RegistrationExecutionResult::Completed(artifact) = &execution {
            let record = Self::to_registration_record(artifact);
            self.latest_registration_record = Some(record.clone());
            if let Some(host) = self.resolve_host_for_launch(&artifact.host_id) {
                self.latest_launch_request = Self::to_launch_request(host, &record);
            } else {
                self.latest_launch_request = None;
            }
            let _ = self
                .registration_sink
                .persist_registration_record(&artifact.host_id, &record);
        }

        let registration = Self::to_registration_snapshot(execution);
        let registration_phase = registration.phase.clone();
        self.snapshot.registration = registration.clone();
        self.snapshot.registration_host_id = registration.host_id.clone();
        self.snapshot.message = registration.message.clone();
        self.snapshot.phase = match registration_phase {
            app_core::RegistrationPhase::Completed => app_core::SessionPhase::Idle,
            app_core::RegistrationPhase::Cancelled => app_core::SessionPhase::Idle,
            app_core::RegistrationPhase::Failed => app_core::SessionPhase::Error,
            _ => app_core::SessionPhase::Registering,
        };
        self.bump_updated_at();
    }

    fn apply_control_execution(&mut self, execution: psengine_ctrl::ControlSessionExecutionResult) {
        match execution {
            psengine_ctrl::ControlSessionExecutionResult::Connecting {
                host_id, message, ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Connecting;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(message);
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
            }
            psengine_ctrl::ControlSessionExecutionResult::Authenticating {
                host_id,
                message,
                ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Authenticating;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(message);
            }
            psengine_ctrl::ControlSessionExecutionResult::AwaitingLoginPin {
                host_id,
                message,
                pin_incorrect,
                reported_rp_version,
                application_reason,
                ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Authenticating;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                let base = if pin_incorrect {
                    format!("{message} (pinIncorrect=true)")
                } else {
                    message
                };
                self.snapshot.message = Some(Self::append_control_diagnostics(
                    base,
                    reported_rp_version,
                    application_reason,
                ));
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
            }
            psengine_ctrl::ControlSessionExecutionResult::Ready {
                host_id, message, ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Streaming;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(message);
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
            }
            psengine_ctrl::ControlSessionExecutionResult::Interrupted {
                host_id,
                message,
                reported_rp_version,
                application_reason,
                interruption_reason,
                resume_attempt,
                resume_attempt_limit,
                ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Error;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(Self::append_control_diagnostics(
                    message,
                    reported_rp_version,
                    application_reason,
                ));
                self.snapshot.recovery.interrupted = true;
                self.snapshot.recovery.resume_attempt = resume_attempt;
                self.snapshot.recovery.resume_attempt_limit = resume_attempt_limit;
                self.snapshot.recovery.interruption_reason = interruption_reason;
            }
            psengine_ctrl::ControlSessionExecutionResult::Noop { message, .. } => {
                self.snapshot.message = Some(message);
            }
            psengine_ctrl::ControlSessionExecutionResult::Cancelled {
                host_id, message, ..
            }
            | psengine_ctrl::ControlSessionExecutionResult::Disconnected {
                host_id, message, ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Idle;
                self.snapshot.active_host_id = None;
                self.snapshot.pending_host_id = host_id;
                self.snapshot.message = Some(message);
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
            }
            psengine_ctrl::ControlSessionExecutionResult::Failed {
                host_id,
                message,
                reported_rp_version,
                application_reason,
                ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Error;
                self.snapshot.active_host_id = host_id.clone();
                self.snapshot.pending_host_id = host_id;
                self.snapshot.message = Some(Self::append_control_diagnostics(
                    message,
                    reported_rp_version,
                    application_reason,
                ));
            }
        }
    }

    fn append_control_diagnostics(
        message: String,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
    ) -> String {
        let mut diagnostics = Vec::new();
        if let Some(version) = reported_rp_version {
            let trimmed = version.trim();
            if !trimmed.is_empty() {
                diagnostics.push(format!("rpVersion={trimmed}"));
            }
        }
        if let Some(reason) = application_reason {
            let trimmed = reason.trim();
            if !trimmed.is_empty() {
                diagnostics.push(format!("appReason={trimmed}"));
            }
        }
        if diagnostics.is_empty() {
            message
        } else {
            format!("{message} ({})", diagnostics.join(", "))
        }
    }

    fn bump_updated_at(&mut self) {
        let now = Utc::now().to_rfc3339();
        self.snapshot.updated_at = now.clone();
        self.snapshot.registration.updated_at = now;
    }

    fn to_registration_record(
        artifact: &psengine_registry::RegistrationArtifact,
    ) -> app_core::HostRegistrationRecord {
        app_core::HostRegistrationRecord {
            rp_regist_key: artifact.rp_regist_key.clone(),
            rp_key: artifact.rp_key.clone(),
            rp_key_type: artifact.rp_key_type,
            server_mac: artifact.server_mac.clone(),
            server_nickname: artifact.server_nickname.clone(),
            completed_at: artifact.completed_at.clone(),
            ap_ssid: artifact.ap_ssid.clone(),
            ap_bssid: artifact.ap_bssid.clone(),
            ap_key: artifact.ap_key.clone(),
            ap_name: artifact.ap_name.clone(),
        }
    }

    fn resolve_host_for_launch(&self, host_id: &str) -> Option<app_core::HostDetail> {
        self.adapter.resolve_registration_target(host_id).ok()
    }

    fn to_launch_request(
        host: app_core::HostDetail,
        record: &app_core::HostRegistrationRecord,
    ) -> Option<app_core::SessionLaunchRequest> {
        let host_address = host.address?;
        if host_address.trim().is_empty() {
            return None;
        }
        Some(app_core::SessionLaunchRequest {
            host_id: host.id,
            host_address,
            platform: host.platform,
            credentials: app_core::SessionCredentialMaterial {
                rp_regist_key: record.rp_regist_key.clone(),
                rp_key: record.rp_key.clone(),
                rp_key_type: record.rp_key_type,
                server_mac: record.server_mac.clone(),
            },
            server_nickname: record.server_nickname.clone(),
            ap_ssid: record.ap_ssid.clone(),
            ap_bssid: record.ap_bssid.clone(),
            ap_key: record.ap_key.clone(),
            ap_name: record.ap_name.clone(),
            created_at: record.completed_at.clone(),
        })
    }

    fn build_launch_request_from_host(
        host: &app_core::HostDetail,
    ) -> Result<app_core::SessionLaunchRequest, SessionError> {
        let host_address = host
            .address
            .clone()
            .filter(|address| !address.trim().is_empty())
            .ok_or_else(|| {
                SessionError::InvalidOperation(
                    "connection target requires a valid address".to_string(),
                )
            })?;
        let record = host.registration_record.clone().ok_or_else(|| {
            SessionError::InvalidOperation(
                "connection target requires registration credentials".to_string(),
            )
        })?;
        Ok(app_core::SessionLaunchRequest {
            host_id: host.id.clone(),
            host_address,
            platform: host.platform.clone(),
            credentials: app_core::SessionCredentialMaterial {
                rp_regist_key: record.rp_regist_key.clone(),
                rp_key: record.rp_key.clone(),
                rp_key_type: record.rp_key_type,
                server_mac: record.server_mac.clone(),
            },
            server_nickname: record.server_nickname.clone(),
            ap_ssid: record.ap_ssid.clone(),
            ap_bssid: record.ap_bssid.clone(),
            ap_key: record.ap_key.clone(),
            ap_name: record.ap_name.clone(),
            created_at: record.completed_at.clone(),
        })
    }
}
