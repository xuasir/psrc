use super::{ControlEngineState, StartFlowInput, StatefulControlSessionEngine};
use crate::{
    ControlProtocolError, ControlSessionCommand, ControlSessionEngine,
    ControlSessionExecutionResult, ControlSessionStartRequest, ControlSignal, RESUME_ATTEMPT_LIMIT,
};

impl ControlSessionEngine for StatefulControlSessionEngine {
    fn install_remote_socket(
        &mut self,
        socket: std::net::UdpSocket,
        config: psengine_remote::rudp::Config,
    ) -> Result<(), ControlProtocolError> {
        self.real
            .as_mut()
            .ok_or(ControlProtocolError::Unavailable)?
            .install_remote_socket(socket, config)
    }
    fn request_remote_switch(&mut self) -> Result<(), ControlProtocolError> {
        self.real
            .as_mut()
            .ok_or(ControlProtocolError::Unavailable)?
            .request_remote_switch()
    }
    fn remote_data_port_ready(&mut self) -> Result<(), ControlProtocolError> {
        self.real
            .as_mut()
            .ok_or(ControlProtocolError::Unavailable)?
            .remote_data_port_ready()
    }
    fn install_registered_socket(
        &mut self,
        socket: std::net::UdpSocket,
        config: psengine_remote::rudp::Config,
        seed: psengine_remote::rudp::HandshakeSeed,
    ) -> Result<(), ControlProtocolError> {
        self.real
            .as_mut()
            .ok_or(ControlProtocolError::Unavailable)?
            .install_registered_socket(socket, config, seed)
    }
    fn restore_lan_transport(&mut self) {
        if let Some(real) = self.real.as_mut() {
            real.restore_lan_transport();
        }
    }
    fn control_context(&self) -> Option<crate::ControlSessionContext> {
        self.real
            .as_ref()
            .and_then(ControlSessionEngine::control_context)
    }
    fn execute(
        &mut self,
        command: ControlSessionCommand,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        if let Some(real) = &mut self.real {
            return real.execute(command);
        }
        match command {
            ControlSessionCommand::Configure(_) | ControlSessionCommand::SendControl(_) => {
                Err(ControlProtocolError::Unavailable)
            }
            ControlSessionCommand::Start(ControlSessionStartRequest { launch_request, .. }) => {
                if !matches!(self.state, ControlEngineState::Idle) {
                    return Err(ControlProtocolError::InvalidPhase(
                        "control session already started".to_string(),
                    ));
                }
                if launch_request.host_id.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "host id is required".to_string(),
                    ));
                }
                if launch_request.host_address.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "host address is required".to_string(),
                    ));
                }
                if launch_request.credentials.rp_regist_key.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "registration key is required".to_string(),
                    ));
                }
                if launch_request.credentials.rp_key.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "session key is required".to_string(),
                    ));
                }
                let input = StartFlowInput {
                    host_id: launch_request.host_id,
                    host_address: launch_request.host_address,
                    platform: launch_request.platform,
                    credentials: launch_request.credentials,
                };
                self.control_signal_source.reset()?;
                self.resume_context = Some(input.clone());
                self.resume_attempts = 0;
                self.start_or_resume_flow(input)
            }
            ControlSessionCommand::SubmitLoginPin { pin } => {
                let host_id = match &self.state {
                    ControlEngineState::AwaitingLoginPin { host_id, .. } => host_id.clone(),
                    ControlEngineState::Idle => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is not waiting for login PIN".to_string(),
                        ));
                    }
                    ControlEngineState::Ready { .. } => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is already ready".to_string(),
                        ));
                    }
                    ControlEngineState::Interrupted { .. } => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is interrupted, resume first".to_string(),
                        ));
                    }
                };
                if pin.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "login PIN is required".to_string(),
                    ));
                }
                let now = self.clock.now_rfc3339();
                if pin.trim() != "1234" {
                    self.state = ControlEngineState::AwaitingLoginPin {
                        host_id: host_id.clone(),
                        pin_incorrect: true,
                    };
                    return Ok(ControlSessionExecutionResult::AwaitingLoginPin {
                        host_id,
                        at: now,
                        message: "Control session rejected login PIN, please retry".to_string(),
                        pin_incorrect: true,
                        reported_rp_version: None,
                        application_reason: None,
                    });
                }

                self.state = ControlEngineState::Ready {
                    host_id: host_id.clone(),
                };
                Ok(ControlSessionExecutionResult::Ready {
                    host_id,
                    at: now,
                    message: "Control session authenticated and ready".to_string(),
                })
            }
            ControlSessionCommand::ReportTransportInterruption { reason } => {
                if reason.trim().is_empty() {
                    return Err(ControlProtocolError::InvalidRequest(
                        "interruption reason is required".to_string(),
                    ));
                }
                let now = self.clock.now_rfc3339();
                let host_id = match &self.state {
                    ControlEngineState::AwaitingLoginPin { host_id, .. }
                    | ControlEngineState::Ready { host_id } => host_id.clone(),
                    ControlEngineState::Interrupted { .. } => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is already interrupted".to_string(),
                        ));
                    }
                    ControlEngineState::Idle => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is not active".to_string(),
                        ));
                    }
                };
                self.state = ControlEngineState::Interrupted {
                    host_id: host_id.clone(),
                    reason: reason.trim().to_string(),
                };
                self.resume_attempts = 0;
                Ok(ControlSessionExecutionResult::Interrupted {
                    host_id,
                    at: now,
                    message: format!(
                        "Control transport interrupted, waiting for resume ({})",
                        reason.trim()
                    ),
                    reported_rp_version: None,
                    application_reason: None,
                    interruption_reason: Some(reason.trim().to_string()),
                    resume_attempt: self.resume_attempts,
                    resume_attempt_limit: RESUME_ATTEMPT_LIMIT,
                })
            }
            ControlSessionCommand::Resume => {
                let (interrupted_host_id, interrupted_reason, resume_context) = match &self.state {
                    ControlEngineState::Interrupted { host_id, reason } => {
                        (host_id.clone(), reason.clone(), self.resume_context.clone())
                    }
                    _ => {
                        return Err(ControlProtocolError::InvalidPhase(
                            "control session is not interrupted".to_string(),
                        ));
                    }
                };
                let input = resume_context.ok_or_else(|| {
                    ControlProtocolError::InvalidPhase(
                        "control session has no resumable context".to_string(),
                    )
                })?;
                let result = self.start_or_resume_flow(input)?;
                Ok(self.handle_resume_result(result, interrupted_host_id, interrupted_reason))
            }
            ControlSessionCommand::ApplySignal { signal } => match signal {
                ControlSignal::TransportInterrupted { reason } => {
                    self.execute(ControlSessionCommand::ReportTransportInterruption { reason })
                }
                ControlSignal::TransportRestored => self.execute(ControlSessionCommand::Resume),
                ControlSignal::LoginPinRequested { pin_incorrect } => {
                    let host_id = match &self.state {
                        ControlEngineState::AwaitingLoginPin { host_id, .. } => host_id.clone(),
                        _ => {
                            return Err(ControlProtocolError::InvalidPhase(
                                "control session is not waiting for login PIN".to_string(),
                            ));
                        }
                    };
                    self.state = ControlEngineState::AwaitingLoginPin {
                        host_id: host_id.clone(),
                        pin_incorrect,
                    };
                    Ok(ControlSessionExecutionResult::AwaitingLoginPin {
                        host_id,
                        at: self.clock.now_rfc3339(),
                        message: if pin_incorrect {
                            "Control session requested login PIN again".to_string()
                        } else {
                            "Control session requested login PIN".to_string()
                        },
                        pin_incorrect,
                        reported_rp_version: None,
                        application_reason: None,
                    })
                }
                ControlSignal::Authenticated => {
                    let host_id = match &self.state {
                        ControlEngineState::AwaitingLoginPin { host_id, .. } => host_id.clone(),
                        _ => {
                            return Err(ControlProtocolError::InvalidPhase(
                                "control session is not waiting for login PIN".to_string(),
                            ));
                        }
                    };
                    self.state = ControlEngineState::Ready {
                        host_id: host_id.clone(),
                    };
                    Ok(ControlSessionExecutionResult::Ready {
                        host_id,
                        at: self.clock.now_rfc3339(),
                        message: "Control session authenticated by control signal".to_string(),
                    })
                }
                ControlSignal::Disconnected { reason } => {
                    let host_id = match &self.state {
                        ControlEngineState::AwaitingLoginPin { host_id, .. }
                        | ControlEngineState::Ready { host_id }
                        | ControlEngineState::Interrupted { host_id, .. } => Some(host_id.clone()),
                        ControlEngineState::Idle => {
                            return Err(ControlProtocolError::InvalidPhase(
                                "control session is not active".to_string(),
                            ));
                        }
                    };
                    self.control_signal_source.reset()?;
                    self.state = ControlEngineState::Idle;
                    self.resume_context = None;
                    self.resume_attempts = 0;
                    Ok(ControlSessionExecutionResult::Disconnected {
                        host_id,
                        at: self.clock.now_rfc3339(),
                        message: match reason {
                            Some(reason) if !reason.trim().is_empty() => {
                                format!("Control session disconnected by signal: {}", reason.trim())
                            }
                            _ => "Control session disconnected by signal".to_string(),
                        },
                    })
                }
            },
            ControlSessionCommand::PollControlSignal => {
                if !self.should_poll_control_signal() {
                    return Ok(ControlSessionExecutionResult::Noop {
                        host_id: None,
                        at: self.clock.now_rfc3339(),
                        message: "Control signal polling skipped because session is not active"
                            .to_string(),
                    });
                }
                let signal = self.control_signal_source.poll_signal()?;
                match signal {
                    Some(signal) => {
                        match self.execute(ControlSessionCommand::ApplySignal { signal }) {
                            Err(ControlProtocolError::InvalidPhase(message)) => {
                                Ok(ControlSessionExecutionResult::Noop {
                                    host_id: self.current_host_id(),
                                    at: self.clock.now_rfc3339(),
                                    message: format!(
                                        "Control signal ignored due to phase mismatch: {message}"
                                    ),
                                })
                            }
                            other => other,
                        }
                    }
                    None => Ok(ControlSessionExecutionResult::Noop {
                        host_id: self.current_host_id(),
                        at: self.clock.now_rfc3339(),
                        message: "Control signal source has no pending signal".to_string(),
                    }),
                }
            }
            ControlSessionCommand::Disconnect => {
                let host_id = match &self.state {
                    ControlEngineState::Idle => None,
                    ControlEngineState::AwaitingLoginPin { host_id, .. }
                    | ControlEngineState::Ready { host_id }
                    | ControlEngineState::Interrupted { host_id, .. } => Some(host_id.clone()),
                };
                self.control_signal_source.reset()?;
                self.state = ControlEngineState::Idle;
                self.resume_context = None;
                self.resume_attempts = 0;
                Ok(ControlSessionExecutionResult::Disconnected {
                    host_id,
                    at: self.clock.now_rfc3339(),
                    message: "Control session disconnected".to_string(),
                })
            }
            ControlSessionCommand::CancelPending => {
                let host_id = match &self.state {
                    ControlEngineState::Idle => None,
                    ControlEngineState::AwaitingLoginPin { host_id, .. }
                    | ControlEngineState::Ready { host_id }
                    | ControlEngineState::Interrupted { host_id, .. } => Some(host_id.clone()),
                };
                self.control_signal_source.reset()?;
                self.state = ControlEngineState::Idle;
                self.resume_context = None;
                self.resume_attempts = 0;
                Ok(ControlSessionExecutionResult::Cancelled {
                    host_id,
                    at: self.clock.now_rfc3339(),
                    message: "Pending control session cancelled".to_string(),
                })
            }
        }
    }
}

impl StatefulControlSessionEngine {
    fn current_host_id(&self) -> Option<String> {
        match &self.state {
            ControlEngineState::Idle => None,
            ControlEngineState::AwaitingLoginPin { host_id, .. }
            | ControlEngineState::Ready { host_id }
            | ControlEngineState::Interrupted { host_id, .. } => Some(host_id.clone()),
        }
    }

    fn should_poll_control_signal(&self) -> bool {
        matches!(
            self.state,
            ControlEngineState::AwaitingLoginPin { .. }
                | ControlEngineState::Ready { .. }
                | ControlEngineState::Interrupted { .. }
        )
    }
}
