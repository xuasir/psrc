use crate::{
    build_lan_prepare, build_lan_prepare_with_provider, parse_lan_response_artifact,
    parse_response_envelope_from_header_text, DefaultSimulatedRegistrationTransport,
    LanFinalizeCryptoInput, PlaceholderRegistrationCryptoProvider, RegistrationCommand,
    RegistrationCryptoProvider, RegistrationEngine, RegistrationExecutionResult,
    RegistrationPreparedPlan, RegistrationProtocolError, RegistrationTransport,
    RegistrationTransportRequest, StubRegistrationEngine,
};
use chrono::Utc;
use std::sync::Mutex;

impl RegistrationEngine for StubRegistrationEngine {
    fn execute(
        &self,
        command: RegistrationCommand,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError> {
        match command {
            RegistrationCommand::Prepare { draft } => {
                if draft.host_id.trim().is_empty() {
                    return Err(RegistrationProtocolError::InvalidInput(
                        "host id is required".to_string(),
                    ));
                }
                if draft.address.trim().is_empty() {
                    return Err(RegistrationProtocolError::InvalidInput(
                        "host address is required".to_string(),
                    ));
                }
                let now = Utc::now().to_rfc3339();
                let plan_id = format!("reg-plan-{}", now);
                let lan_prepare = build_lan_prepare(&draft, &plan_id)?;
                Ok(RegistrationExecutionResult::Prepared(
                    RegistrationPreparedPlan {
                        plan_id,
                        phase: app_core::RegistrationPhase::Preparing,
                        host_id: draft.host_id,
                        lan_prepare,
                        next_command_hint: "SubmitPin".to_string(),
                        message: "Registration target validated, plan prepared".to_string(),
                        prepared_at: now,
                    },
                ))
            }
            RegistrationCommand::Cancel => {
                let now = Utc::now().to_rfc3339();
                Ok(RegistrationExecutionResult::Cancelled(
                    app_core::RegistrationSnapshot {
                        phase: app_core::RegistrationPhase::Cancelled,
                        host_id: None,
                        updated_at: now,
                        message: Some("Registration cancelled".to_string()),
                    },
                ))
            }
            RegistrationCommand::SubmitPin { .. }
            | RegistrationCommand::SubmitCredentials { .. }
            | RegistrationCommand::Finalize => Err(RegistrationProtocolError::InvalidPhase(
                "command is not available in stub engine".to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EngineStage {
    Idle,
    Prepared,
    PinSubmitted,
    CredentialsSubmitted,
}

#[derive(Debug, Clone)]
struct ActiveContext {
    plan_id: String,
    host_id: String,
    host_address: String,
    platform: app_core::HostPlatform,
    prepared: crate::LanPreparedRequest,
    credentials_payload: Option<String>,
}

#[derive(Debug, Clone)]
struct EngineState {
    stage: EngineStage,
    context: Option<ActiveContext>,
}

pub struct StatefulRegistrationEngine {
    state: Mutex<EngineState>,
    crypto_provider: Box<dyn RegistrationCryptoProvider>,
    transport_provider: Box<dyn RegistrationTransport>,
}

impl StatefulRegistrationEngine {
    pub fn new() -> Self {
        Self::new_with_dependencies(
            Box::new(PlaceholderRegistrationCryptoProvider),
            Box::new(DefaultSimulatedRegistrationTransport),
        )
    }

    pub fn new_with_crypto_provider(crypto_provider: Box<dyn RegistrationCryptoProvider>) -> Self {
        Self::new_with_dependencies(
            crypto_provider,
            Box::new(DefaultSimulatedRegistrationTransport),
        )
    }

    pub fn new_with_dependencies(
        crypto_provider: Box<dyn RegistrationCryptoProvider>,
        transport_provider: Box<dyn RegistrationTransport>,
    ) -> Self {
        Self {
            state: Mutex::new(EngineState {
                stage: EngineStage::Idle,
                context: None,
            }),
            crypto_provider,
            transport_provider,
        }
    }

    fn ensure_non_empty(value: &str, field: &str) -> Result<(), RegistrationProtocolError> {
        if value.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(format!(
                "{field} is required"
            )));
        }
        Ok(())
    }

    fn build_progress_snapshot(
        phase: app_core::RegistrationPhase,
        host_id: Option<String>,
        message: impl Into<String>,
    ) -> app_core::RegistrationSnapshot {
        app_core::RegistrationSnapshot {
            phase,
            host_id,
            updated_at: Utc::now().to_rfc3339(),
            message: Some(message.into()),
        }
    }

    fn current_context(state: &EngineState) -> Result<ActiveContext, RegistrationProtocolError> {
        state.context.clone().ok_or_else(|| {
            RegistrationProtocolError::InvalidPhase(
                "registration context is missing; call Prepare first".to_string(),
            )
        })
    }
}

impl Default for StatefulRegistrationEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RegistrationEngine for StatefulRegistrationEngine {
    fn execute(
        &self,
        command: RegistrationCommand,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        match command {
            RegistrationCommand::Prepare { draft } => {
                Self::ensure_non_empty(&draft.host_id, "host id")?;
                Self::ensure_non_empty(&draft.address, "host address")?;
                let now = Utc::now().to_rfc3339();
                let plan_id = format!("reg-plan-{}", now);
                let prepared = build_lan_prepare_with_provider(
                    &draft,
                    &plan_id,
                    self.crypto_provider.as_ref(),
                )?;
                state.stage = EngineStage::Prepared;
                state.context = Some(ActiveContext {
                    plan_id: plan_id.clone(),
                    host_id: draft.host_id.clone(),
                    host_address: draft.address.clone(),
                    platform: draft.platform.clone(),
                    prepared: prepared.clone(),
                    credentials_payload: None,
                });
                Ok(RegistrationExecutionResult::Prepared(
                    RegistrationPreparedPlan {
                        plan_id,
                        phase: app_core::RegistrationPhase::Preparing,
                        host_id: draft.host_id,
                        lan_prepare: prepared,
                        next_command_hint: "SubmitPin".to_string(),
                        message: "Registration target validated, plan prepared".to_string(),
                        prepared_at: now,
                    },
                ))
            }
            RegistrationCommand::SubmitPin { pin } => {
                if state.stage != EngineStage::Prepared {
                    return Err(RegistrationProtocolError::InvalidPhase(
                        "SubmitPin requires Prepared stage".to_string(),
                    ));
                }
                Self::ensure_non_empty(&pin, "pin")?;
                let context = Self::current_context(&state)?;
                state.stage = EngineStage::PinSubmitted;
                Ok(RegistrationExecutionResult::Progressed(
                    Self::build_progress_snapshot(
                        app_core::RegistrationPhase::SubmittingCredentials,
                        Some(context.host_id),
                        format!(
                            "PIN accepted, ready to submit credentials (planId={})",
                            context.plan_id
                        ),
                    ),
                ))
            }
            RegistrationCommand::SubmitCredentials { payload } => {
                if state.stage != EngineStage::PinSubmitted {
                    return Err(RegistrationProtocolError::InvalidPhase(
                        "SubmitCredentials requires PinSubmitted stage".to_string(),
                    ));
                }
                Self::ensure_non_empty(&payload, "credentials payload")?;
                let mut context = Self::current_context(&state)?;
                context.credentials_payload = Some(payload);
                state.context = Some(context.clone());
                state.stage = EngineStage::CredentialsSubmitted;
                Ok(RegistrationExecutionResult::Progressed(
                    Self::build_progress_snapshot(
                        app_core::RegistrationPhase::Finalizing,
                        Some(context.host_id),
                        format!(
                            "Credentials submitted, finalizing registration (planId={})",
                            context.plan_id
                        ),
                    ),
                ))
            }
            RegistrationCommand::Finalize => {
                if state.stage != EngineStage::CredentialsSubmitted {
                    return Err(RegistrationProtocolError::InvalidPhase(
                        "Finalize requires CredentialsSubmitted stage".to_string(),
                    ));
                }
                let context = Self::current_context(&state)?;
                let credentials_payload = context.credentials_payload.clone().ok_or_else(|| {
                    RegistrationProtocolError::InvalidPhase(
                        "Finalize requires submitted credentials payload".to_string(),
                    )
                })?;
                let transport_response =
                    self.transport_provider
                        .exchange(&RegistrationTransportRequest {
                            plan_id: context.plan_id.clone(),
                            host_id: context.host_id.clone(),
                            host_address: context.host_address.clone(),
                            request_path: context.prepared.request_path.clone(),
                            request_header: context.prepared.request_header.clone(),
                            encrypted_request_payload_bytes: context
                                .prepared
                                .encrypted_payload_bytes
                                .clone(),
                            credentials_payload,
                            platform_metadata: context.prepared.platform_metadata.clone(),
                        })?;
                if transport_response.status_code < 200 || transport_response.status_code >= 300 {
                    let application_reason = transport_response
                        .response_headers
                        .iter()
                        .find(|header| header.key.eq_ignore_ascii_case("RP-Application-Reason"))
                        .map(|header| header.value.clone());
                    return Err(RegistrationProtocolError::TransportRejected {
                        status_code: transport_response.status_code,
                        application_reason,
                        message: "registration transport returned unexpected status".to_string(),
                    });
                }
                let decrypted = self
                    .crypto_provider
                    .decrypt_finalize(&LanFinalizeCryptoInput {
                        plan_id: context.plan_id.clone(),
                        request_path: context.prepared.request_path.clone(),
                        encrypted_payload_bytes: transport_response
                            .encrypted_response_payload_bytes,
                        expected_counter: transport_response.response_counter,
                    })?;
                let decrypted_header_text = String::from_utf8(decrypted.decrypted_payload_bytes)
                    .map_err(|_| {
                        RegistrationProtocolError::InvalidInput(
                            "decrypted finalize payload is not valid utf-8".to_string(),
                        )
                    })?;
                let envelope = parse_response_envelope_from_header_text(&decrypted_header_text)?;
                let artifact =
                    parse_lan_response_artifact(&context.host_id, context.platform, &envelope)?;
                state.stage = EngineStage::Idle;
                state.context = None;
                Ok(RegistrationExecutionResult::Completed(artifact))
            }
            RegistrationCommand::Cancel => {
                state.stage = EngineStage::Idle;
                state.context = None;
                Ok(RegistrationExecutionResult::Cancelled(
                    Self::build_progress_snapshot(
                        app_core::RegistrationPhase::Cancelled,
                        None,
                        "Registration cancelled",
                    ),
                ))
            }
        }
    }
}
