use super::*;

impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    pub fn configure_control(
        &mut self,
        options: psengine_ctrl::ControlSessionOptions,
    ) -> Result<(), SessionError> {
        self.control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Configure(options))
            .map_err(Self::map_control_error)?;
        Ok(())
    }

    pub fn send_control(
        &mut self,
        command: psengine_ctrl::ControlCommand,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        self.control_engine
            .execute(psengine_ctrl::ControlSessionCommand::SendControl(command))
            .map_err(Self::map_control_error)?;
        Ok(self.accepted())
    }

    pub fn control_context(&self) -> Option<psengine_ctrl::ControlSessionContext> {
        self.control_engine.control_context()
    }

    /// 平台按真实请求呈现 PIN 输入，布尔值表示上一次 PIN 被主机拒绝。
    pub fn pending_console_login_pin(&self) -> Option<bool> {
        self.pending_login_pin
    }

    pub fn control_event_revision(&self) -> u64 {
        self.control_event_revision
    }

    pub fn drain_control_events(&mut self) -> Vec<psengine_ctrl::ControlEventRecord> {
        self.control_events.drain(..).collect()
    }

    pub fn connect(
        &mut self,
        host_id: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        if self.remote.is_some() {
            return Err(SessionError::InvalidOperation(
                "结束远程会话后可开始LAN连接".into(),
            ));
        }
        self.adapter.validate_connection_target(&host_id)?;
        let host = self.adapter.resolve_connection_target(&host_id)?;
        let mut launch_request = if let Some(request) = self.latest_launch_request.as_ref() {
            if request.host_id == host.id {
                request.clone()
            } else {
                self.build_launch_request_from_host(&host)?
            }
        } else {
            self.build_launch_request_from_host(&host)?
        };
        // 兼容旧版将 DDP 端口写入 LAN 配对的记录，缓存启动也经过同一修正。
        if let Some(target) = launch_request.target.as_mut() {
            let discovery_port = host
                .discovery
                .as_ref()
                .and_then(|observation| observation.protocol_data.host_request_port);
            if target.registration_port == 9295
                && matches!(target.session_port, 987 | 997 | 9302)
                && discovery_port == Some(target.session_port)
            {
                target.session_port = 9295;
            }
        }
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
        self.control_events.clear();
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
        self.apply_protocol_control_signal(mapped)
    }

    pub fn apply_protocol_control_signal(
        &mut self,
        mapped: psengine_ctrl::ControlSignal,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        if self.remote.is_some()
            && matches!(mapped, psengine_ctrl::ControlSignal::TransportRestored)
        {
            return self.resume_remote();
        }
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::ApplySignal { signal: mapped })
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn poll_control_signal(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        self.poll_remote_signal()?;
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::PollControlSignal)
            .map_err(Self::map_control_error)?;
        if matches!(
            execution,
            psengine_ctrl::ControlSessionExecutionResult::Noop { .. }
        ) {
            return Ok(self.accepted());
        }
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn resume(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        if self.remote.is_some() {
            return self.resume_remote();
        }
        let execution = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Resume)
            .map_err(Self::map_control_error)?;
        self.apply_control_execution(execution);
        self.bump_updated_at();
        Ok(self.accepted())
    }

    pub fn disconnect(&mut self) -> app_core::SessionActionResult {
        self.pending_login_pin = None;
        self.stop_remote();
        self.stop_media();
        let _ = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Disconnect)
            .map(|execution| self.apply_control_execution(execution));
        self.control_engine.restore_lan_transport();
        self.remote = None;
        self.snapshot.phase = app_core::SessionPhase::Idle;
        self.snapshot.control_ready = false;
        self.snapshot.active_host_id = None;
        self.snapshot.pending_host_id = None;
        self.snapshot.registration_host_id = None;
        self.latest_registration_record = None;
        self.latest_launch_request = None;
        self.control_events.clear();
        self.snapshot.registration = app_core::RegistrationSnapshot {
            phase: app_core::RegistrationPhase::Idle,
            host_id: None,
            updated_at: self.clock.now_rfc3339(),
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

    pub(super) fn map_control_error(error: psengine_ctrl::ControlProtocolError) -> SessionError {
        match error {
            psengine_ctrl::ControlProtocolError::InvalidRequest(message)
            | psengine_ctrl::ControlProtocolError::InvalidPhase(message) => {
                SessionError::InvalidOperation(message)
            }
            psengine_ctrl::ControlProtocolError::Unavailable => SessionError::Unavailable,
            other => SessionError::InvalidOperation(other.to_string()),
        }
    }

    pub(super) fn apply_control_execution(
        &mut self,
        execution: psengine_ctrl::ControlSessionExecutionResult,
    ) {
        match &execution {
            psengine_ctrl::ControlSessionExecutionResult::AwaitingLoginPin {
                pin_incorrect,
                ..
            } => {
                self.pending_login_pin = Some(*pin_incorrect);
            }
            psengine_ctrl::ControlSessionExecutionResult::Noop { .. }
            | psengine_ctrl::ControlSessionExecutionResult::ProtocolEvent { .. } => {}
            _ => self.pending_login_pin = None,
        }
        if self.remote.is_some()
            && matches!(
                execution,
                psengine_ctrl::ControlSessionExecutionResult::Ready { .. }
            )
        {
            self.remote_failed("远程启动需要真实控制上下文和媒体协商事件".into());
            return;
        }
        if matches!(
            execution,
            psengine_ctrl::ControlSessionExecutionResult::Interrupted { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Failed { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Cancelled { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Disconnected { .. }
        ) {
            self.stop_remote();
        }
        if matches!(
            execution,
            psengine_ctrl::ControlSessionExecutionResult::Connecting { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Interrupted { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Failed { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Cancelled { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Disconnected { .. }
        ) {
            self.control_events.clear();
            self.stop_media();
        }
        if !matches!(
            execution,
            psengine_ctrl::ControlSessionExecutionResult::Noop { .. }
                | psengine_ctrl::ControlSessionExecutionResult::Ready { .. }
                | psengine_ctrl::ControlSessionExecutionResult::ControlReady { .. }
                | psengine_ctrl::ControlSessionExecutionResult::ProtocolEvent { .. }
        ) {
            self.snapshot.control_ready = false;
        }
        match execution {
            psengine_ctrl::ControlSessionExecutionResult::ProtocolEvent {
                host_id,
                at,
                event,
                ..
            } => {
                if matches!(event, psengine_ctrl::ControlEvent::RemoteDataPortRequested) {
                    if let Err(error) = self.request_remote_data_port() {
                        self.remote_failed(error.to_string());
                    }
                    return;
                }
                if self.remote.is_some()
                    && matches!(event, psengine_ctrl::ControlEvent::StreamSwitchAcknowledged)
                {
                    if let Err(error) = self.remote_switch_acknowledged() {
                        self.remote_failed(error.to_string());
                    }
                }
                // 保存最近事件供媒体/平台消费者读取，领域历史保持有界。
                if self.control_events.len() == 64 {
                    self.control_events.pop_front();
                }
                self.control_events
                    .push_back(psengine_ctrl::ControlEventRecord { host_id, at, event });
                self.control_event_revision = self.control_event_revision.saturating_add(1);
            }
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
                self.snapshot.control_ready = true;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(message);
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
            }
            psengine_ctrl::ControlSessionExecutionResult::ControlReady {
                host_id,
                message,
                context,
                ..
            } => {
                self.snapshot.phase = app_core::SessionPhase::Authenticating;
                self.snapshot.control_ready = true;
                self.snapshot.active_host_id = Some(host_id.clone());
                self.snapshot.pending_host_id = Some(host_id);
                self.snapshot.message = Some(message);
                self.snapshot.recovery.interrupted = false;
                self.snapshot.recovery.resume_attempt = 0;
                self.snapshot.recovery.interruption_reason = None;
                if self.remote.is_some() {
                    if let Err(error) = self.remote_control_ready() {
                        self.remote_failed(error.to_string());
                    }
                } else if self.media_engine.enabled() {
                    if let Err(error) = self.start_media_after_control(&context) {
                        self.interrupt_media(error.to_string());
                    }
                }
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
                self.control_engine.restore_lan_transport();
                self.remote = None;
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
                if self.remote.is_some() {
                    self.snapshot.recovery.interruption_reason = self.snapshot.message.clone();
                }
            }
        }
        self.preserve_remote_recovery();
    }

    pub(super) fn append_control_diagnostics(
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

    pub(super) fn resolve_host_for_launch(&self, host_id: &str) -> Option<app_core::HostDetail> {
        self.adapter.resolve_registration_target(host_id).ok()
    }

    pub(super) fn to_launch_request(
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
            platform: record
                .target
                .as_ref()
                .map(|target| target.profile.platform())
                .unwrap_or(host.platform),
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
            target: record.target.clone(),
        })
    }

    pub(super) fn build_launch_request_from_host(
        &self,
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
        let record = self
            .registration_sink
            .resolve_registration_record(&record)?;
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
            target: record.target.clone(),
        })
    }
}
