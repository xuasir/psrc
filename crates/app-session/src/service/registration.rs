use super::*;

impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    pub fn start_registration(
        &mut self,
        host_id: String,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        self.start_registration_with_input(
            host_id,
            psengine_registry::HostPreparationInput::default(),
        )
    }

    pub fn prepare_registration(
        &self,
        host_id: &str,
        input: &psengine_registry::HostPreparationInput,
    ) -> Result<psengine_registry::HostPreparation, SessionError> {
        let host = self.adapter.resolve_registration_target(host_id)?;
        psengine_registry::prepare_host_at(&host, input, &self.clock.now_rfc3339())
            .map_err(Self::map_registration_error)
    }

    pub fn start_registration_with_input(
        &mut self,
        host_id: String,
        input: psengine_registry::HostPreparationInput,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        let preparation = self.prepare_registration(&host_id, &input)?;
        if !preparation.ready {
            return Err(SessionError::PreparationRequired(preparation.requirements));
        }
        if matches!(
            self.snapshot.phase,
            app_core::SessionPhase::Connecting
                | app_core::SessionPhase::Authenticating
                | app_core::SessionPhase::Streaming
                | app_core::SessionPhase::Disconnecting
                | app_core::SessionPhase::Registering
        ) {
            return Err(SessionError::InvalidOperation(
                "当前操作结束后可开始新配对".into(),
            ));
        }
        let host = self.adapter.resolve_registration_target(&host_id)?;
        let profile = preparation
            .profile
            .ok_or_else(|| SessionError::InvalidOperation("需要协议分档".into()))?;
        let prepared = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Prepare {
                draft: psengine_registry::RegistrationRequestDraft {
                    host_id: host.id.clone(),
                    host_name: host.name,
                    address: preparation.address.as_str().into(),
                    platform: profile.platform(),
                    mode: psengine_registry::RegistrationMode::LanPin,
                    psn_online_id: None,
                    psn_account_id: None,
                    local_address: None,
                    profile,
                    registration_port: preparation.registration_port,
                    session_port: preparation.session_port,
                    account_kind: input.account_kind,
                },
            })
            .map_err(Self::map_registration_error)?;
        self.snapshot.phase = app_core::SessionPhase::Registering;
        self.latest_registration_record = None;
        self.latest_launch_request = None;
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
        self.apply_registration_execution(result)?;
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
        self.apply_registration_execution(result)?;
        Ok(self.accepted())
    }

    pub fn finalize_registration(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let execution = self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Finalize)
            .map_err(Self::map_registration_error);
        let execution = match execution {
            Ok(value) => value,
            Err(error) => {
                self.registration_failed(&error);
                return Err(error);
            }
        };
        self.apply_registration_execution(execution)?;
        Ok(self.accepted())
    }

    fn registration_failed(&mut self, error: &SessionError) {
        let cancelled = matches!(error, SessionError::RegistrationCancelled);
        self.snapshot.phase = if cancelled {
            app_core::SessionPhase::Idle
        } else {
            app_core::SessionPhase::Error
        };
        self.snapshot.registration.phase = if cancelled {
            app_core::RegistrationPhase::Cancelled
        } else {
            app_core::RegistrationPhase::Failed
        };
        self.snapshot.registration.message = Some(error.to_string());
        self.snapshot.message = Some(error.to_string());
        self.latest_registration_record = None;
        self.latest_launch_request = None;
        self.bump_updated_at();
    }

    pub fn cancel_registration(&mut self) -> app_core::SessionActionResult {
        match self
            .registration_engine
            .execute(psengine_registry::RegistrationCommand::Cancel)
        {
            Ok(result) => {
                let _ = self.apply_registration_execution(result);
                self.accepted()
            }
            Err(error) => {
                self.snapshot.phase = app_core::SessionPhase::Error;
                self.snapshot.registration = app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Failed,
                    host_id: self.snapshot.registration.host_id.clone(),
                    updated_at: self.clock.now_rfc3339(),
                    message: Some(format!("Registration cancel failed: {}", error)),
                };
                self.snapshot.message = self.snapshot.registration.message.clone();
                self.bump_updated_at();
                self.accepted()
            }
        }
    }

    pub(super) fn map_registration_error(
        error: psengine_registry::RegistrationProtocolError,
    ) -> SessionError {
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
            psengine_registry::RegistrationProtocolError::Cancelled => {
                SessionError::RegistrationCancelled
            }
            psengine_registry::RegistrationProtocolError::Timeout => {
                SessionError::RegistrationTimeout
            }
            psengine_registry::RegistrationProtocolError::Network(message) => {
                SessionError::RegistrationNetwork(message)
            }
            psengine_registry::RegistrationProtocolError::InvalidResponse(message) => {
                SessionError::RegistrationInvalidResponse(message)
            }
        }
    }

    pub(super) fn to_registration_snapshot(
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

    pub(super) fn apply_registration_execution(
        &mut self,
        execution: psengine_registry::RegistrationExecutionResult,
    ) -> Result<(), SessionError> {
        if let psengine_registry::RegistrationExecutionResult::Completed(artifact) = &execution {
            let record = Self::to_registration_record(artifact);
            let cancellation = self
                .registration_engine
                .cancellation_token()
                .unwrap_or_default();
            let saved = match self
                .registration_sink
                .persist_registration_record_cancellable(&artifact.host_id, &record, &cancellation)
            {
                Ok(saved) => saved,
                Err(error) => {
                    self.registration_failed(&error);
                    return Err(error);
                }
            };
            self.latest_registration_record = Some(saved);
            if let Some(host) = self.resolve_host_for_launch(&artifact.host_id) {
                self.latest_launch_request = Self::to_launch_request(host, &record);
            }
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
        Ok(())
    }

    pub(super) fn to_registration_record(
        artifact: &psengine_registry::RegistrationArtifact,
    ) -> app_core::HostRegistrationRecord {
        app_core::HostRegistrationRecord {
            target: artifact.target.clone(),
            credential_ref: None,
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
}
