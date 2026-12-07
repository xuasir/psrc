use super::*;

impl StatefulRegistrationEngine {
    pub(super) fn finalize_active(
        &self,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError> {
        let context = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| RegistrationProtocolError::Unavailable)?;
            if state.stage != EngineStage::CredentialsSubmitted {
                return Err(RegistrationProtocolError::InvalidPhase(
                    "Finalize requires CredentialsSubmitted stage".into(),
                ));
            }
            let context = Self::current_context(&state)?;
            state.stage = EngineStage::Exchanging;
            context
        };
        // 网络等待期间释放状态锁，使取消入口可直接通知同一操作。
        let result = self
            .exchange_plan(&context)
            .map_err(RegistrationProtocolError::response_error);
        let mut state = self
            .state
            .lock()
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        let current = state
            .context
            .as_ref()
            .is_some_and(|active| active.plan_id == context.plan_id)
            && state.stage == EngineStage::Exchanging;
        let result = if current && !context.cancellation.is_cancelled() {
            result
        } else {
            Err(RegistrationProtocolError::Cancelled)
        };
        if current {
            state.stage = EngineStage::Idle;
            state.context = None;
        }
        drop(state);
        self.crypto_provider.discard_context(&context.plan_id);
        result
    }

    fn exchange_plan(
        &self,
        context: &ActiveContext,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError> {
        let response = self.transport_provider.exchange_cancellable(
            &RegistrationTransportRequest {
                plan_id: context.plan_id.clone(),
                host_id: context.host_id.clone(),
                host_address: context.host_address.clone(),
                request_path: context.prepared.request_path.clone(),
                request_header: context.prepared.request_header.clone(),
                encrypted_request_payload_bytes: context.prepared.encrypted_payload_bytes.clone(),
                platform_metadata: context.prepared.platform_metadata.clone(),
                registration_port: context.draft.registration_port,
                local_address: context.draft.local_address.clone(),
            },
            &context.cancellation,
        )?;
        if response.status_code != 200 {
            return Err(RegistrationProtocolError::TransportRejected {
                status_code: response.status_code,
                application_reason: response
                    .response_headers
                    .iter()
                    .find(|h| h.key.eq_ignore_ascii_case("RP-Application-Reason"))
                    .map(|h| h.value.clone()),
                message: "registration transport returned unexpected status".into(),
            });
        }
        let decrypted = self
            .crypto_provider
            .decrypt_finalize(&LanFinalizeCryptoInput {
                plan_id: context.plan_id.clone(),
                request_path: context.prepared.request_path.clone(),
                encrypted_payload_bytes: response.encrypted_response_payload_bytes,
                expected_counter: response.response_counter,
            })?;
        let plaintext = zeroize::Zeroizing::new(decrypted.decrypted_payload_bytes);
        let text = std::str::from_utf8(&plaintext).map_err(|_| {
            RegistrationProtocolError::InvalidInput("注册响应解密内容需要 UTF-8".into())
        })?;
        let wrapped = zeroize::Zeroizing::new(if text.starts_with("HTTP/") {
            text.to_string()
        } else {
            format!("HTTP/1.1 200 OK\r\n{text}")
        });
        let envelope = parse_response_envelope_from_header_text(&wrapped)?;
        let mut artifact =
            parse_lan_response_artifact(&context.host_id, context.platform.clone(), &envelope)?;
        artifact.completed_at = self.clock.now_rfc3339();
        artifact.target = Some(app_core::HostRegistrationTarget {
            profile: context.draft.profile,
            registration_port: context.draft.registration_port,
            session_port: context.draft.session_port,
            psn_account_id: context.pairing_account_id.clone(),
        });
        Ok(RegistrationExecutionResult::Completed(artifact))
    }
}
