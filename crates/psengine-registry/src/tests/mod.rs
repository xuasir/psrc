use super::{
    RegistrationCommand, RegistrationExecutionResult, RegistrationMode, RegistrationRequestDraft,
    StatefulRegistrationEngine, StubRegistrationEngine,
};
use crate::{RegistrationCryptoProvider, RegistrationEngine};
use std::sync::{Arc, Mutex};

fn draft() -> RegistrationRequestDraft {
    RegistrationRequestDraft {
        profile: crate::RegistrationProtocolProfile::Ps5V1,
        registration_port: 9295,
        session_port: 9295,
        account_kind: crate::RegistrationAccountKind::AccountId,
        host_id: "host-a".to_string(),
        host_name: "Host A".to_string(),
        address: "192.168.1.2".to_string(),
        platform: app_core::HostPlatform::Ps5,
        mode: RegistrationMode::LanPin,
        psn_online_id: None,
        psn_account_id: Some("AQIDBAUGBwg=".to_string()),
        local_address: Some("10.0.2.15".to_string()),
    }
}

#[derive(Clone, Default)]
struct RecordingTransport {
    calls: Arc<Mutex<Vec<super::RegistrationTransportRequest>>>,
}

impl super::RegistrationTransport for RecordingTransport {
    fn exchange(
        &self,
        request: &super::RegistrationTransportRequest,
    ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError> {
        let mut calls = self
            .calls
            .lock()
            .map_err(|_| super::RegistrationProtocolError::Unavailable)?;
        calls.push(request.clone());
        drop(calls);
        let header = format!(
            "HTTP/1.1 200 OK\r\n{}: {}\r\nRP-KeyType: 5\r\nRP-Key: {}\r\n{}: {}\r\n{}: Demo Console\r\n\r\n",
            request.platform_metadata.regist_key_header,
            super::pseudo_hex(&request.plan_id, 16),
            super::pseudo_hex(&format!("rp-{}", request.plan_id), 16),
            request.platform_metadata.mac_header,
            super::pseudo_hex(&format!("mac-{}", request.plan_id), 6),
            request.platform_metadata.nickname_header,
        );
        let sealed = super::seal_lan_payload_frame(
            &request.plan_id,
            &request.request_path,
            2,
            header.as_bytes(),
        )?;
        Ok(super::RegistrationTransportResponse {
            status_code: 200,
            response_headers: Vec::new(),
            encrypted_response_payload_bytes: sealed.encrypted_payload_bytes,
            response_counter: 2,
        })
    }
}

struct FixedCryptoProvider;

impl super::RegistrationCryptoProvider for FixedCryptoProvider {
    fn encrypt_prepare(
        &self,
        _input: &super::LanPrepareCryptoInput,
    ) -> Result<super::LanPrepareCryptoOutput, super::RegistrationProtocolError> {
        Ok(super::LanPrepareCryptoOutput {
            encrypted_payload_bytes: vec![1, 2, 3, 4],
            metadata: super::LanEncryptionPlaceholder {
                scheme: "test-provider".to_string(),
                counter: 99,
                nonce_hex: "00112233445566778899aabb".to_string(),
                tag_hex: "00112233445566778899aabbccddeeff".to_string(),
                note: "fixed".to_string(),
            },
        })
    }
}

struct EmptyResponseTransport;

impl super::RegistrationTransport for EmptyResponseTransport {
    fn exchange(
        &self,
        _request: &super::RegistrationTransportRequest,
    ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError> {
        Ok(super::RegistrationTransportResponse {
            status_code: 200,
            response_headers: Vec::new(),
            encrypted_response_payload_bytes: Vec::new(),
            response_counter: 2,
        })
    }
}

struct NonSuccessStatusTransport;

impl super::RegistrationTransport for NonSuccessStatusTransport {
    fn exchange(
        &self,
        _request: &super::RegistrationTransportRequest,
    ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError> {
        Ok(super::RegistrationTransportResponse {
            status_code: 503,
            response_headers: vec![super::RegistrationHeader {
                key: "RP-Application-Reason".to_string(),
                value: "0x80108b00".to_string(),
            }],
            encrypted_response_payload_bytes: vec![1, 2, 3],
            response_counter: 0,
        })
    }
}

struct InvalidHeaderCryptoProvider;

impl super::RegistrationCryptoProvider for InvalidHeaderCryptoProvider {
    fn encrypt_prepare(
        &self,
        input: &super::LanPrepareCryptoInput,
    ) -> Result<super::LanPrepareCryptoOutput, super::RegistrationProtocolError> {
        super::PlaceholderRegistrationCryptoProvider.encrypt_prepare(input)
    }

    fn decrypt_finalize(
        &self,
        _input: &super::LanFinalizeCryptoInput,
    ) -> Result<super::LanFinalizeCryptoOutput, super::RegistrationProtocolError> {
        Ok(super::LanFinalizeCryptoOutput {
            decrypted_payload_bytes: b"invalid-header-without-status-line".to_vec(),
            metadata: super::LanEncryptionPlaceholder {
                scheme: "test-provider".to_string(),
                counter: 2,
                nonce_hex: "00112233445566778899aabb".to_string(),
                tag_hex: "00112233445566778899aabbccddeeff".to_string(),
                note: "invalid header payload".to_string(),
            },
        })
    }
}

mod context;
mod crypto;
mod parsing;
mod wire_vectors;
mod workflow;
