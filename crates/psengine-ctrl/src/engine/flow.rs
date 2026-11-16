use super::{ControlEngineState, StartFlowInput, StatefulControlSessionEngine};
use crate::{
    compute_retry_rp_version, evaluate_session_response, expected_rp_version_for_platform,
    parse_session_response_envelope_from_header_text, ControlChannelHandshakeOutcome,
    ControlChannelHandshakeRequest, ControlProtocolError, ControlSessionExecutionResult,
    SessionRequestBuildInput, SessionRequestResult, SessionRequestTransportRequest,
    CONTROL_CHANNEL_HANDSHAKE_RETRY_LIMIT, RESUME_ATTEMPT_LIMIT, SESSION_NONCE_LEN,
    SESSION_REQUEST_PORT, SESSION_TRANSPORT_RETRY_LIMIT,
};
use chrono::Utc;

impl StatefulControlSessionEngine {
    pub(super) fn handle_resume_result(
        &mut self,
        result: ControlSessionExecutionResult,
        interrupted_host_id: String,
        interrupted_reason: String,
    ) -> ControlSessionExecutionResult {
        match result {
            ControlSessionExecutionResult::AwaitingLoginPin { .. }
            | ControlSessionExecutionResult::Ready { .. } => {
                self.resume_attempts = 0;
                result
            }
            ControlSessionExecutionResult::Failed {
                message,
                reported_rp_version,
                application_reason,
                ..
            } => {
                self.resume_attempts = self.resume_attempts.saturating_add(1);
                if self.resume_attempts <= RESUME_ATTEMPT_LIMIT {
                    let attempt = self.resume_attempts;
                    self.state = ControlEngineState::Interrupted {
                        host_id: interrupted_host_id.clone(),
                        reason: interrupted_reason.clone(),
                    };
                    ControlSessionExecutionResult::Interrupted {
                        host_id: interrupted_host_id,
                        at: Utc::now().to_rfc3339(),
                        message: format!(
                            "Control session resume attempt {attempt}/{RESUME_ATTEMPT_LIMIT} failed: {message}"
                        ),
                        reported_rp_version,
                        application_reason,
                        interruption_reason: Some(interrupted_reason),
                        resume_attempt: attempt,
                        resume_attempt_limit: RESUME_ATTEMPT_LIMIT,
                    }
                } else {
                    self.state = ControlEngineState::Idle;
                    self.resume_context = None;
                    self.resume_attempts = 0;
                    ControlSessionExecutionResult::Failed {
                        host_id: Some(interrupted_host_id),
                        at: Utc::now().to_rfc3339(),
                        message: format!(
                            "Control session resume exceeded limit ({RESUME_ATTEMPT_LIMIT}): {message}"
                        ),
                        reported_rp_version,
                        application_reason,
                    }
                }
            }
            other => other,
        }
    }

    pub(super) fn start_or_resume_flow(
        &mut self,
        input: StartFlowInput,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        let now = Utc::now().to_rfc3339();
        let initial_expected_rp_version =
            expected_rp_version_for_platform(&input.platform).to_string();
        let mut current_expected_rp_version = initial_expected_rp_version.clone();
        let mut request_result = match self.execute_session_request_with_transport_retry(
            &input,
            &current_expected_rp_version,
            &now,
        ) {
            Ok(result) => result,
            Err(failed) => return Ok(failed),
        };
        if let SessionRequestResult::VersionMismatch {
            reported_rp_version,
            ..
        } = &request_result
        {
            if let Some(retry_rp_version) =
                compute_retry_rp_version(&current_expected_rp_version, reported_rp_version)
            {
                current_expected_rp_version = retry_rp_version;
                request_result = match self.execute_session_request_with_transport_retry(
                    &input,
                    &current_expected_rp_version,
                    &now,
                ) {
                    Ok(result) => result,
                    Err(failed) => return Ok(failed),
                };
            }
        }
        match request_result {
            SessionRequestResult::Success {
                nonce,
                reported_rp_version,
            } => {
                let handshake_outcome = match self.execute_control_handshake_with_retry(
                    &input,
                    nonce,
                    &current_expected_rp_version,
                    reported_rp_version.clone(),
                    &now,
                ) {
                    Ok(outcome) => outcome,
                    Err(failed) => return Ok(failed),
                };
                match handshake_outcome {
                    ControlChannelHandshakeOutcome::AwaitingLoginPin {
                        message,
                        application_reason,
                    } => {
                        self.state = ControlEngineState::AwaitingLoginPin {
                            host_id: input.host_id.clone(),
                            pin_incorrect: false,
                        };
                        Ok(ControlSessionExecutionResult::AwaitingLoginPin {
                            host_id: input.host_id,
                            at: now,
                            message,
                            pin_incorrect: false,
                            reported_rp_version,
                            application_reason,
                        })
                    }
                    ControlChannelHandshakeOutcome::Ready {
                        message,
                        application_reason: _,
                    } => {
                        self.state = ControlEngineState::Ready {
                            host_id: input.host_id.clone(),
                        };
                        Ok(ControlSessionExecutionResult::Ready {
                            host_id: input.host_id,
                            at: now,
                            message,
                        })
                    }
                    ControlChannelHandshakeOutcome::Rejected {
                        message,
                        application_reason,
                    } => {
                        self.state = ControlEngineState::Idle;
                        Ok(ControlSessionExecutionResult::Failed {
                            host_id: Some(input.host_id),
                            at: now,
                            message,
                            reported_rp_version,
                            application_reason,
                        })
                    }
                }
            }
            SessionRequestResult::VersionMismatch {
                reported_rp_version,
                application_reason,
            } => {
                self.state = ControlEngineState::Idle;
                Ok(ControlSessionExecutionResult::Failed {
                    host_id: Some(input.host_id),
                    at: now,
                    message: format!(
                        "Control session rp version mismatch (expected={}, reported={})",
                        initial_expected_rp_version, reported_rp_version
                    ),
                    reported_rp_version: Some(reported_rp_version),
                    application_reason,
                })
            }
            SessionRequestResult::ApplicationRejected {
                application_reason,
                reported_rp_version,
            } => {
                self.state = ControlEngineState::Idle;
                Ok(ControlSessionExecutionResult::Failed {
                    host_id: Some(input.host_id),
                    at: now,
                    message: format!(
                        "Control session rejected by application reason {}",
                        application_reason
                    ),
                    reported_rp_version,
                    application_reason: Some(application_reason),
                })
            }
            SessionRequestResult::NonceInvalid {
                reported_rp_version,
                application_reason,
                message,
            } => {
                self.state = ControlEngineState::Idle;
                Ok(ControlSessionExecutionResult::Failed {
                    host_id: Some(input.host_id),
                    at: now,
                    message: format!("Control session request invalid: {message}"),
                    reported_rp_version,
                    application_reason,
                })
            }
            SessionRequestResult::HeaderInvalid { message } => {
                self.state = ControlEngineState::Idle;
                Ok(ControlSessionExecutionResult::Failed {
                    host_id: Some(input.host_id),
                    at: now,
                    message: format!("Control session request invalid: {message}"),
                    reported_rp_version: None,
                    application_reason: None,
                })
            }
        }
    }

    fn execute_control_handshake_with_retry(
        &self,
        input: &StartFlowInput,
        nonce: [u8; SESSION_NONCE_LEN],
        expected_rp_version: &str,
        reported_rp_version: Option<String>,
        now: &str,
    ) -> Result<ControlChannelHandshakeOutcome, ControlSessionExecutionResult> {
        let mut attempts = 0_usize;
        loop {
            match self.execute_control_handshake_once(
                input,
                nonce,
                expected_rp_version,
                reported_rp_version.clone(),
                now,
            ) {
                Ok(outcome) => return Ok(outcome),
                Err(ControlHandshakeAttemptError::TransientUnavailable(failed)) => {
                    if attempts >= CONTROL_CHANNEL_HANDSHAKE_RETRY_LIMIT {
                        return Err(failed);
                    }
                    attempts += 1;
                }
                Err(ControlHandshakeAttemptError::Terminal(failed)) => return Err(failed),
            }
        }
    }

    fn execute_control_handshake_once(
        &self,
        input: &StartFlowInput,
        nonce: [u8; SESSION_NONCE_LEN],
        expected_rp_version: &str,
        reported_rp_version: Option<String>,
        now: &str,
    ) -> Result<ControlChannelHandshakeOutcome, ControlHandshakeAttemptError> {
        let handshake_request = ControlChannelHandshakeRequest {
            host_id: input.host_id.clone(),
            host: input.host_address.clone(),
            platform: input.platform.clone(),
            session_nonce: nonce,
            expected_rp_version: expected_rp_version.to_string(),
            reported_rp_version,
            mode: self.mode,
        };
        match self.control_channel_transport.handshake(&handshake_request) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                let failed = ControlSessionExecutionResult::Failed {
                    host_id: Some(input.host_id.clone()),
                    at: now.to_string(),
                    message: format!("Control channel handshake failed: {error}"),
                    reported_rp_version: None,
                    application_reason: None,
                };
                if matches!(error, ControlProtocolError::Unavailable) {
                    Err(ControlHandshakeAttemptError::TransientUnavailable(failed))
                } else {
                    Err(ControlHandshakeAttemptError::Terminal(failed))
                }
            }
        }
    }

    fn execute_session_request_with_transport_retry(
        &self,
        input: &StartFlowInput,
        expected_rp_version: &str,
        now: &str,
    ) -> Result<SessionRequestResult, ControlSessionExecutionResult> {
        let mut attempts = 0_usize;
        loop {
            match self.execute_session_request_once(input, expected_rp_version, now) {
                Ok(result) => return Ok(result),
                Err(SessionRequestAttemptError::TransientTransportUnavailable(failed)) => {
                    if attempts >= SESSION_TRANSPORT_RETRY_LIMIT {
                        return Err(failed);
                    }
                    attempts += 1;
                }
                Err(SessionRequestAttemptError::Terminal(failed)) => return Err(failed),
            }
        }
    }

    fn execute_session_request_once(
        &self,
        input: &StartFlowInput,
        expected_rp_version: &str,
        now: &str,
    ) -> Result<SessionRequestResult, SessionRequestAttemptError> {
        let built = match crate::build_session_request(&SessionRequestBuildInput {
            host: input.host_address.clone(),
            port: SESSION_REQUEST_PORT,
            platform: input.platform.clone(),
            rp_regist_key: input.credentials.rp_regist_key.clone(),
            rp_version: expected_rp_version.to_string(),
        }) {
            Ok(built) => built,
            Err(error) => {
                return Err(SessionRequestAttemptError::Terminal(
                    ControlSessionExecutionResult::Failed {
                        host_id: Some(input.host_id.clone()),
                        at: now.to_string(),
                        message: format!("Control session request build failed: {error}"),
                        reported_rp_version: None,
                        application_reason: None,
                    },
                ));
            }
        };
        let response_header_text =
            match self
                .session_request_transport
                .exchange(&SessionRequestTransportRequest {
                    host: input.host_address.clone(),
                    port: SESSION_REQUEST_PORT,
                    request_header_text: built.request_header_text,
                    expected_rp_version: expected_rp_version.to_string(),
                    mode: self.mode,
                }) {
                Ok(header) => header,
                Err(error) => {
                    let failed = ControlSessionExecutionResult::Failed {
                        host_id: Some(input.host_id.clone()),
                        at: now.to_string(),
                        message: format!("Control session transport failed: {error}"),
                        reported_rp_version: None,
                        application_reason: None,
                    };
                    return if matches!(error, ControlProtocolError::Unavailable) {
                        Err(SessionRequestAttemptError::TransientTransportUnavailable(
                            failed,
                        ))
                    } else {
                        Err(SessionRequestAttemptError::Terminal(failed))
                    };
                }
            };
        let envelope = match parse_session_response_envelope_from_header_text(&response_header_text)
        {
            Ok(envelope) => envelope,
            Err(error) => {
                return Err(SessionRequestAttemptError::Terminal(
                    ControlSessionExecutionResult::Failed {
                        host_id: Some(input.host_id.clone()),
                        at: now.to_string(),
                        message: format!("Control session failed to parse response: {}", error),
                        reported_rp_version: None,
                        application_reason: None,
                    },
                ));
            }
        };
        Ok(evaluate_session_response(expected_rp_version, envelope))
    }
}

enum SessionRequestAttemptError {
    TransientTransportUnavailable(ControlSessionExecutionResult),
    Terminal(ControlSessionExecutionResult),
}

enum ControlHandshakeAttemptError {
    TransientUnavailable(ControlSessionExecutionResult),
    Terminal(ControlSessionExecutionResult),
}
