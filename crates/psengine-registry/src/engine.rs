mod finalize;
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
    Exchanging,
}

#[derive(Debug, Clone)]
struct ActiveContext {
    pairing_account_id: Option<String>,
    plan_id: String,
    host_id: String,
    host_address: String,
    platform: app_core::HostPlatform,
    prepared: crate::LanPreparedRequest,
    draft: crate::RegistrationRequestDraft,
    pin: Option<crate::PairingPin>,
    cancellation: app_core::CancellationToken,
}

#[derive(Debug, Clone)]
struct EngineState {
    stage: EngineStage,
    context: Option<ActiveContext>,
    generation: u64,
    cancellation: Option<app_core::CancellationToken>,
}

pub struct StatefulRegistrationEngine {
    state: Mutex<EngineState>,
    clock: app_core::ClockRef,
    crypto_provider: Box<dyn RegistrationCryptoProvider>,
    transport_provider: Box<dyn RegistrationTransport>,
}

impl StatefulRegistrationEngine {
    pub fn with_clock(mut self, clock: app_core::ClockRef) -> Self {
        self.clock = clock;
        self
    }

    pub fn new() -> Self {
        Self::new_with_dependencies(
            Box::new(crate::RpRegistrationCryptoProvider::default()),
            Box::new(crate::TcpLanRegistrationTransport::default()),
        )
    }

    pub fn simulated() -> Self {
        Self::new_with_dependencies(
            Box::new(PlaceholderRegistrationCryptoProvider),
            Box::new(DefaultSimulatedRegistrationTransport),
        )
    }

    pub fn simulated_with_crypto_provider(
        crypto_provider: Box<dyn RegistrationCryptoProvider>,
    ) -> Self {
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
                generation: 0,
                cancellation: None,
            }),
            clock: app_core::system_clock(),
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
        &self,
        phase: app_core::RegistrationPhase,
        host_id: Option<String>,
        message: impl Into<String>,
    ) -> app_core::RegistrationSnapshot {
        app_core::RegistrationSnapshot {
            phase,
            host_id,
            updated_at: self.clock.now_rfc3339(),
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
        if matches!(command, RegistrationCommand::Finalize) {
            return self.finalize_active();
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        match command {
            RegistrationCommand::Prepare { draft } => {
                if state.stage != EngineStage::Idle {
                    return Err(RegistrationProtocolError::InvalidPhase(
                        "当前配对结束后可准备新操作".into(),
                    ));
                }
                Self::ensure_non_empty(&draft.host_id, "host id")?;
                Self::ensure_non_empty(&draft.address, "host address")?;
                let now = self.clock.now_rfc3339();
                let generation = state
                    .generation
                    .checked_add(1)
                    .ok_or(RegistrationProtocolError::Unavailable)?;
                let plan_id = format!("reg-plan-{generation}-{now}");
                let prepared = build_lan_prepare(&draft, &plan_id)?;
                state.generation = generation;
                state.stage = EngineStage::Prepared;
                state.context = Some(ActiveContext {
                    pairing_account_id: None,
                    plan_id: plan_id.clone(),
                    host_id: draft.host_id.clone(),
                    host_address: draft.address.clone(),
                    platform: draft.platform.clone(),
                    prepared: prepared.clone(),
                    draft: draft.clone(),
                    pin: None,
                    cancellation: app_core::CancellationToken::default(),
                });
                state.cancellation = state.context.as_ref().map(|c| c.cancellation.clone());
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
                let pin = zeroize::Zeroizing::new(pin);
                let pin = crate::PairingPin::parse(&pin)?;
                let mut context = Self::current_context(&state)?;
                context.pin = Some(pin);
                state.context = Some(context.clone());
                state.stage = EngineStage::PinSubmitted;
                Ok(RegistrationExecutionResult::Progressed(
                    self.build_progress_snapshot(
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
                let payload = zeroize::Zeroizing::new(payload);
                Self::ensure_non_empty(&payload, "credentials payload")?;
                let mut context = Self::current_context(&state)?;
                // LAN 凭据入口消费真实账号值；选择旧版 Online ID 时沿用同一请求链。
                if context.draft.account_kind == crate::RegistrationAccountKind::OnlineId {
                    context.draft.psn_account_id = None;
                    context.draft.psn_online_id =
                        Some(crate::OnlineId::parse(&payload)?.as_str().into());
                } else {
                    context.draft.psn_online_id = None;
                    context.draft.psn_account_id =
                        Some(crate::AccountId::parse(&payload)?.to_base64());
                }
                let pin = context.pin.as_ref().ok_or_else(|| {
                    RegistrationProtocolError::InvalidPhase("需要先提交配对 PIN".into())
                })?;
                context.prepared = build_lan_prepare_with_provider(
                    &context.draft,
                    &context.plan_id,
                    pin,
                    self.crypto_provider.as_ref(),
                )?;
                use zeroize::Zeroize;
                context.pairing_account_id = context.draft.psn_account_id.clone();
                context.prepared.inner_header.zeroize();
                context.prepared.payload_bytes.zeroize();
                if let Some(mut value) = context.draft.psn_account_id.take() {
                    value.zeroize();
                }
                if let Some(mut value) = context.draft.psn_online_id.take() {
                    value.zeroize();
                }
                context.pin = None;
                state.context = Some(context.clone());
                state.stage = EngineStage::CredentialsSubmitted;
                Ok(RegistrationExecutionResult::Progressed(
                    self.build_progress_snapshot(
                        app_core::RegistrationPhase::Finalizing,
                        Some(context.host_id),
                        format!(
                            "Credentials submitted, finalizing registration (planId={})",
                            context.plan_id
                        ),
                    ),
                ))
            }
            RegistrationCommand::Finalize => unreachable!("finalize handled before locking"),
            RegistrationCommand::Cancel => {
                if let Some(cancellation) = state.cancellation.take() {
                    cancellation.cancel();
                }
                if let Some(context) = &state.context {
                    context.cancellation.cancel();
                    self.crypto_provider.discard_context(&context.plan_id);
                }
                state.stage = EngineStage::Idle;
                state.context = None;
                Ok(RegistrationExecutionResult::Cancelled(
                    self.build_progress_snapshot(
                        app_core::RegistrationPhase::Cancelled,
                        None,
                        "Registration cancelled",
                    ),
                ))
            }
        }
    }
    fn request_cancel(&self) {
        if let Some(cancellation) = self.cancellation_token() {
            cancellation.cancel();
        }
    }
    fn cancellation_token(&self) -> Option<app_core::CancellationToken> {
        self.state.lock().ok().and_then(|s| s.cancellation.clone())
    }
}
