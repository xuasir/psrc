mod engine;
mod parse;
mod prepare;

pub use engine::StatefulRegistrationEngine;
pub use parse::{parse_lan_response_artifact, parse_response_envelope_from_header_text};
pub(crate) use prepare::build_lan_prepare_with_provider;
pub(crate) use prepare::{build_lan_prepare, pseudo_hex};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationRequestDraft {
    pub host_id: String,
    pub host_name: String,
    pub address: String,
    pub platform: app_core::HostPlatform,
    pub mode: RegistrationMode,
    pub psn_online_id: Option<String>,
    pub psn_account_id: Option<String>,
    pub local_address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationMode {
    LanPin,
    PsnAuto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationCommand {
    Prepare { draft: RegistrationRequestDraft },
    SubmitPin { pin: String },
    SubmitCredentials { payload: String },
    Finalize,
    Cancel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationPreparedPlan {
    pub plan_id: String,
    pub phase: app_core::RegistrationPhase,
    pub host_id: String,
    pub lan_prepare: LanPreparedRequest,
    pub next_command_hint: String,
    pub message: String,
    pub prepared_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LanPreparedRequest {
    pub request_path: String,
    pub request_header: String,
    pub inner_header: String,
    pub payload_bytes: Vec<u8>,
    pub encrypted_payload_bytes: Vec<u8>,
    pub platform_metadata: LanPlatformMetadata,
    pub ambassador_hex: String,
    pub encryption_placeholder: LanEncryptionPlaceholder,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LanPlatformMetadata {
    pub client_type: String,
    pub rp_version: Option<String>,
    pub regist_key_header: String,
    pub mac_header: String,
    pub nickname_header: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LanEncryptionPlaceholder {
    pub scheme: String,
    pub counter: u64,
    pub nonce_hex: String,
    pub tag_hex: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationHeader {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationResponseEnvelope {
    pub status_code: u16,
    pub headers: Vec<RegistrationHeader>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanPrepareCryptoInput {
    pub plan_id: String,
    pub request_path: String,
    pub inner_header: String,
    pub payload_bytes: Vec<u8>,
    pub counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanPrepareCryptoOutput {
    pub encrypted_payload_bytes: Vec<u8>,
    pub metadata: LanEncryptionPlaceholder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanFinalizeCryptoInput {
    pub plan_id: String,
    pub request_path: String,
    pub encrypted_payload_bytes: Vec<u8>,
    pub expected_counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanFinalizeCryptoOutput {
    pub decrypted_payload_bytes: Vec<u8>,
    pub metadata: LanEncryptionPlaceholder,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationArtifact {
    pub host_id: String,
    pub rp_regist_key: String,
    pub rp_key: String,
    pub rp_key_type: u32,
    pub server_mac: String,
    pub server_nickname: Option<String>,
    pub ap_ssid: Option<String>,
    pub ap_bssid: Option<String>,
    pub ap_key: Option<String>,
    pub ap_name: Option<String>,
    pub completed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationExecutionResult {
    Prepared(RegistrationPreparedPlan),
    Progressed(app_core::RegistrationSnapshot),
    Completed(RegistrationArtifact),
    Cancelled(app_core::RegistrationSnapshot),
}

#[derive(Debug, thiserror::Error)]
pub enum RegistrationProtocolError {
    #[error("Invalid registration input: {0}")]
    InvalidInput(String),
    #[error("Unsupported operation in current phase: {0}")]
    InvalidPhase(String),
    #[error(
        "Registration transport rejected (status={status_code}, reason={application_reason:?}): {message}"
    )]
    TransportRejected {
        status_code: u16,
        application_reason: Option<String>,
        message: String,
    },
    #[error("Registration protocol unavailable")]
    Unavailable,
}

pub trait RegistrationEngine: Send + Sync {
    fn execute(
        &self,
        command: RegistrationCommand,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationTransportRequest {
    pub plan_id: String,
    pub host_id: String,
    pub host_address: String,
    pub request_path: String,
    pub request_header: String,
    pub encrypted_request_payload_bytes: Vec<u8>,
    pub credentials_payload: String,
    pub platform_metadata: LanPlatformMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationTransportResponse {
    pub status_code: u16,
    pub response_headers: Vec<RegistrationHeader>,
    pub encrypted_response_payload_bytes: Vec<u8>,
    pub response_counter: u64,
}

pub trait RegistrationTransport: Send + Sync {
    fn exchange(
        &self,
        request: &RegistrationTransportRequest,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError>;
}

pub trait RegistrationCryptoProvider: Send + Sync {
    fn encrypt_prepare(
        &self,
        input: &LanPrepareCryptoInput,
    ) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError>;

    fn decrypt_finalize(
        &self,
        _input: &LanFinalizeCryptoInput,
    ) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
        Err(RegistrationProtocolError::InvalidPhase(
            "decrypt finalize is not supported by current crypto provider".to_string(),
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlaceholderRegistrationCryptoProvider;
#[derive(Debug, Clone, Default)]
pub struct DefaultSimulatedRegistrationTransport;

const FRAME_MAGIC: [u8; 4] = *b"PSEG";
const FRAME_VERSION: u8 = 1;
const FRAME_NONCE_LEN: usize = 12;
const FRAME_TAG_LEN: usize = 16;

fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{:02x}", byte));
    }
    output
}

fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut state = 0xcbf29ce484222325u64;
    for part in parts {
        for byte in *part {
            state ^= *byte as u64;
            state = state.wrapping_mul(0x100000001b3);
        }
    }
    state
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn derive_protocol_seed(plan_id: &str, request_path: &str, counter: u64) -> u64 {
    let mut seed = fnv1a64(&[
        plan_id.as_bytes(),
        request_path.as_bytes(),
        &counter.to_be_bytes(),
    ]);
    seed ^= 0x9e3779b97f4a7c15u64;
    seed.rotate_left((counter as u32 & 31) + 1)
}

fn derive_nonce(seed: u64, payload_len: usize) -> [u8; FRAME_NONCE_LEN] {
    let mut state = seed ^ ((payload_len as u64) << 17) ^ 0xa0761d6478bd642fu64;
    let mut nonce = [0u8; FRAME_NONCE_LEN];
    for chunk in nonce.chunks_mut(4) {
        let value = xorshift64(&mut state).to_le_bytes();
        chunk.copy_from_slice(&value[..chunk.len()]);
    }
    nonce
}

fn compute_tag(
    key_seed: u64,
    counter: u64,
    nonce: &[u8],
    ciphertext: &[u8],
) -> [u8; FRAME_TAG_LEN] {
    let mut state_a = key_seed ^ 0x243f6a8885a308d3u64 ^ counter;
    let mut state_b = key_seed.rotate_left(19) ^ 0x13198a2e03707344u64 ^ (ciphertext.len() as u64);
    for (idx, byte) in nonce.iter().chain(ciphertext.iter()).enumerate() {
        let mix = (*byte as u64).wrapping_add((idx as u64).wrapping_mul(0x9e3779b97f4a7c15u64));
        state_a = state_a.rotate_left(7) ^ mix;
        state_a = state_a.wrapping_mul(0xff51afd7ed558ccdu64);
        state_b = state_b.rotate_right(3) ^ state_a.wrapping_add(mix);
        state_b = state_b.wrapping_mul(0xc4ceb9fe1a85ec53u64);
    }

    let mut tag = [0u8; FRAME_TAG_LEN];
    tag[..8].copy_from_slice(&state_a.to_be_bytes());
    tag[8..].copy_from_slice(&state_b.to_be_bytes());
    tag
}

fn tag_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (l, r) in left.iter().zip(right.iter()) {
        diff |= l ^ r;
    }
    diff == 0
}

fn seal_protocol_payload(
    plan_id: &str,
    request_path: &str,
    counter: u64,
    payload_bytes: &[u8],
) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
    if counter == 0 {
        return Err(RegistrationProtocolError::InvalidInput(
            "encryption counter must be greater than zero".to_string(),
        ));
    }
    if payload_bytes.is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "payload bytes are required for registration encryption".to_string(),
        ));
    }

    let key_seed = derive_protocol_seed(plan_id, request_path, counter);
    let nonce = derive_nonce(key_seed, payload_bytes.len());
    let mut keystream_state = key_seed
        ^ fnv1a64(&[
            &nonce,
            &counter.to_be_bytes(),
            &(payload_bytes.len() as u64).to_be_bytes(),
        ]);
    let mut ciphertext = Vec::with_capacity(payload_bytes.len());
    for byte in payload_bytes {
        let key_byte = (xorshift64(&mut keystream_state) & 0xff) as u8;
        ciphertext.push(*byte ^ key_byte);
    }
    let tag = compute_tag(key_seed, counter, &nonce, &ciphertext);

    let mut frame =
        Vec::with_capacity(4 + 1 + 8 + 1 + nonce.len() + 4 + ciphertext.len() + 1 + tag.len());
    frame.extend_from_slice(&FRAME_MAGIC);
    frame.push(FRAME_VERSION);
    frame.extend_from_slice(&counter.to_be_bytes());
    frame.push(FRAME_NONCE_LEN as u8);
    frame.extend_from_slice(&nonce);
    frame.extend_from_slice(&(ciphertext.len() as u32).to_be_bytes());
    frame.extend_from_slice(&ciphertext);
    frame.push(FRAME_TAG_LEN as u8);
    frame.extend_from_slice(&tag);

    Ok(LanPrepareCryptoOutput {
        encrypted_payload_bytes: frame,
        metadata: LanEncryptionPlaceholder {
            scheme: "psengine-reg-frame-v1".to_string(),
            counter,
            nonce_hex: encode_hex(&nonce),
            tag_hex: encode_hex(&tag),
            note: "frame sealed".to_string(),
        },
    })
}

fn open_protocol_payload(
    input: &LanFinalizeCryptoInput,
) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
    let frame = &input.encrypted_payload_bytes;
    if frame.len() < 4 + 1 + 8 + 1 + 4 + 1 {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame is truncated".to_string(),
        ));
    }
    let mut cursor = 0usize;
    if frame.get(cursor..cursor + 4) != Some(&FRAME_MAGIC) {
        return Err(RegistrationProtocolError::InvalidInput(
            "invalid registration crypto frame magic".to_string(),
        ));
    }
    cursor += 4;

    let version = frame[cursor];
    cursor += 1;
    if version != FRAME_VERSION {
        return Err(RegistrationProtocolError::InvalidInput(
            "unsupported registration crypto frame version".to_string(),
        ));
    }

    let counter_slice = frame.get(cursor..cursor + 8).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame counter is truncated".to_string(),
        )
    })?;
    let mut counter_buf = [0u8; 8];
    counter_buf.copy_from_slice(counter_slice);
    let counter = u64::from_be_bytes(counter_buf);
    cursor += 8;
    if input.expected_counter != 0 && counter != input.expected_counter {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame counter mismatch".to_string(),
        ));
    }

    let nonce_len = *frame.get(cursor).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce length is missing".to_string(),
        )
    })? as usize;
    cursor += 1;
    if nonce_len != FRAME_NONCE_LEN {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce length is invalid".to_string(),
        ));
    }
    let nonce = frame.get(cursor..cursor + nonce_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce is truncated".to_string(),
        )
    })?;
    cursor += nonce_len;

    let ciphertext_len_slice = frame.get(cursor..cursor + 4).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame payload length is truncated".to_string(),
        )
    })?;
    let mut ciphertext_len_buf = [0u8; 4];
    ciphertext_len_buf.copy_from_slice(ciphertext_len_slice);
    let ciphertext_len = u32::from_be_bytes(ciphertext_len_buf) as usize;
    cursor += 4;
    let ciphertext = frame.get(cursor..cursor + ciphertext_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame ciphertext is truncated".to_string(),
        )
    })?;
    cursor += ciphertext_len;

    let tag_len = *frame.get(cursor).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag length is missing".to_string(),
        )
    })? as usize;
    cursor += 1;
    if tag_len != FRAME_TAG_LEN {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag length is invalid".to_string(),
        ));
    }
    let tag = frame.get(cursor..cursor + tag_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag is truncated".to_string(),
        )
    })?;
    cursor += tag_len;
    if cursor != frame.len() {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame has trailing bytes".to_string(),
        ));
    }

    let key_seed = derive_protocol_seed(&input.plan_id, &input.request_path, counter);
    let expected_tag = compute_tag(key_seed, counter, nonce, ciphertext);
    if !tag_eq(tag, &expected_tag) {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag mismatch".to_string(),
        ));
    }

    let mut keystream_state = key_seed
        ^ fnv1a64(&[
            nonce,
            &counter.to_be_bytes(),
            &(ciphertext.len() as u64).to_be_bytes(),
        ]);
    let mut plaintext = Vec::with_capacity(ciphertext.len());
    for byte in ciphertext {
        let key_byte = (xorshift64(&mut keystream_state) & 0xff) as u8;
        plaintext.push(*byte ^ key_byte);
    }

    Ok(LanFinalizeCryptoOutput {
        decrypted_payload_bytes: plaintext,
        metadata: LanEncryptionPlaceholder {
            scheme: "psengine-reg-frame-v1".to_string(),
            counter,
            nonce_hex: encode_hex(nonce),
            tag_hex: encode_hex(tag),
            note: "frame opened".to_string(),
        },
    })
}

pub(crate) fn seal_lan_payload_frame(
    plan_id: &str,
    request_path: &str,
    counter: u64,
    payload_bytes: &[u8],
) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
    seal_protocol_payload(plan_id, request_path, counter, payload_bytes)
}

impl RegistrationTransport for DefaultSimulatedRegistrationTransport {
    fn exchange(
        &self,
        request: &RegistrationTransportRequest,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        if request.host_address.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "host address is required for registration transport exchange".to_string(),
            ));
        }
        if request.credentials_payload.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "credentials payload is required for registration transport exchange".to_string(),
            ));
        }
        if request.encrypted_request_payload_bytes.is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "encrypted request payload is required for registration transport exchange"
                    .to_string(),
            ));
        }

        let response_counter = 2;
        let plaintext_header = format!(
            "HTTP/1.1 200 OK\r\n{}: {}\r\nRP-KeyType: 5\r\nRP-Key: {}\r\n{}: {}\r\n{}: Demo Console\r\n\r\n",
            request.platform_metadata.regist_key_header,
            pseudo_hex(&request.plan_id, 16),
            pseudo_hex(&format!("rp-{}", request.plan_id), 16),
            request.platform_metadata.mac_header,
            pseudo_hex(&format!("mac-{}", request.plan_id), 6),
            request.platform_metadata.nickname_header,
        );
        let sealed = seal_lan_payload_frame(
            &request.plan_id,
            &request.request_path,
            response_counter,
            plaintext_header.as_bytes(),
        )?;
        Ok(RegistrationTransportResponse {
            status_code: 200,
            response_headers: Vec::new(),
            encrypted_response_payload_bytes: sealed.encrypted_payload_bytes,
            response_counter,
        })
    }
}

impl RegistrationCryptoProvider for PlaceholderRegistrationCryptoProvider {
    fn encrypt_prepare(
        &self,
        input: &LanPrepareCryptoInput,
    ) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
        if input.inner_header.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "inner header is required for registration encryption".to_string(),
            ));
        }
        seal_protocol_payload(
            &input.plan_id,
            &input.request_path,
            input.counter,
            &input.payload_bytes,
        )
    }

    fn decrypt_finalize(
        &self,
        input: &LanFinalizeCryptoInput,
    ) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
        open_protocol_payload(input)
    }
}

fn has_text(value: &Option<String>) -> bool {
    value.as_ref().is_some_and(|v| !v.trim().is_empty())
}

pub struct StubRegistrationEngine;

#[cfg(test)]
mod tests {
    use super::{
        RegistrationCommand, RegistrationExecutionResult, RegistrationMode,
        RegistrationRequestDraft, StatefulRegistrationEngine, StubRegistrationEngine,
    };
    use crate::{RegistrationCryptoProvider, RegistrationEngine};
    use std::sync::{Arc, Mutex};

    #[test]
    fn stub_engine_prepare_should_create_plan() {
        let engine = StubRegistrationEngine;
        let result = engine
            .execute(RegistrationCommand::Prepare {
                draft: RegistrationRequestDraft {
                    host_id: "host-a".to_string(),
                    host_name: "Host A".to_string(),
                    address: "192.168.1.2".to_string(),
                    platform: app_core::HostPlatform::Ps5,
                    mode: RegistrationMode::LanPin,
                    psn_online_id: None,
                    psn_account_id: Some("QWNjb3VudElk".to_string()),
                    local_address: Some("10.0.2.15".to_string()),
                },
            })
            .expect("prepare should succeed");

        match result {
            RegistrationExecutionResult::Prepared(plan) => {
                assert_eq!(plan.host_id, "host-a");
                assert_eq!(plan.phase, app_core::RegistrationPhase::Preparing);
                assert_eq!(plan.lan_prepare.request_path, "/sie/ps5/rp/sess/rgst");
                assert_eq!(
                    plan.lan_prepare.platform_metadata.regist_key_header,
                    "PS5-RegistKey"
                );
                assert!(plan
                    .lan_prepare
                    .request_header
                    .contains("Connection: close"));
                assert!(plan.lan_prepare.request_header.contains("RP-Version: 10.0"));
                assert!(plan.lan_prepare.inner_header.contains("Np-AccountId"));
                assert!(!plan.lan_prepare.encrypted_payload_bytes.is_empty());
                assert_eq!(
                    plan.lan_prepare.encryption_placeholder.scheme,
                    "psengine-reg-frame-v1"
                );
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn stub_engine_prepare_should_reject_empty_address() {
        let engine = StubRegistrationEngine;
        let error = engine
            .execute(RegistrationCommand::Prepare {
                draft: RegistrationRequestDraft {
                    host_id: "host-a".to_string(),
                    host_name: "Host A".to_string(),
                    address: " ".to_string(),
                    platform: app_core::HostPlatform::Ps5,
                    mode: RegistrationMode::LanPin,
                    psn_online_id: None,
                    psn_account_id: None,
                    local_address: None,
                },
            })
            .expect_err("prepare should fail");
        assert!(error.to_string().contains("host address is required"));
    }

    fn draft() -> RegistrationRequestDraft {
        RegistrationRequestDraft {
            host_id: "host-a".to_string(),
            host_name: "Host A".to_string(),
            address: "192.168.1.2".to_string(),
            platform: app_core::HostPlatform::Ps5,
            mode: RegistrationMode::LanPin,
            psn_online_id: None,
            psn_account_id: Some("QWNjb3VudElk".to_string()),
            local_address: Some("10.0.2.15".to_string()),
        }
    }

    #[test]
    fn prepare_should_use_online_id_branch_for_unknown_platform() {
        let engine = StubRegistrationEngine;
        let result = engine
            .execute(RegistrationCommand::Prepare {
                draft: RegistrationRequestDraft {
                    host_id: "host-legacy".to_string(),
                    host_name: "Legacy PS4".to_string(),
                    address: "192.168.1.9".to_string(),
                    platform: app_core::HostPlatform::Unknown,
                    mode: RegistrationMode::LanPin,
                    psn_online_id: Some("legacy-online-id".to_string()),
                    psn_account_id: None,
                    local_address: Some("10.0.2.15".to_string()),
                },
            })
            .expect("prepare should pass");
        match result {
            RegistrationExecutionResult::Prepared(plan) => {
                assert_eq!(plan.lan_prepare.request_path, "/sce/rp/regist");
                assert!(!plan.lan_prepare.request_header.contains("RP-Version:"));
                assert!(plan
                    .lan_prepare
                    .inner_header
                    .contains("Np-Online-Id: legacy-online-id"));
                assert!(plan
                    .lan_prepare
                    .inner_header
                    .contains("Client-Type: Windows"));
            }
            other => panic!("unexpected prepare result: {other:?}"),
        }
    }

    #[test]
    fn stateful_engine_should_follow_happy_path() {
        let engine = StatefulRegistrationEngine::new();
        let prepared = engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        match prepared {
            RegistrationExecutionResult::Prepared(plan) => {
                assert_eq!(plan.lan_prepare.request_path, "/sie/ps5/rp/sess/rgst");
                assert!(plan
                    .lan_prepare
                    .request_header
                    .contains("POST /sie/ps5/rp/sess/rgst"));
                assert!(!plan.lan_prepare.payload_bytes.is_empty());
                assert_eq!(
                    plan.lan_prepare.platform_metadata.regist_key_header,
                    "PS5-RegistKey"
                );
                assert_ne!(
                    plan.lan_prepare.payload_bytes,
                    plan.lan_prepare.encrypted_payload_bytes
                );
            }
            other => panic!("unexpected prepare result: {other:?}"),
        }

        let pin = engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect("submit pin should pass");
        match pin {
            RegistrationExecutionResult::Progressed(snapshot) => {
                assert_eq!(
                    snapshot.phase,
                    app_core::RegistrationPhase::SubmittingCredentials
                );
            }
            other => panic!("unexpected pin result: {other:?}"),
        }

        let credentials = engine
            .execute(RegistrationCommand::SubmitCredentials {
                payload: "cred-payload".to_string(),
            })
            .expect("submit credentials should pass");
        match credentials {
            RegistrationExecutionResult::Progressed(snapshot) => {
                assert_eq!(snapshot.phase, app_core::RegistrationPhase::Finalizing);
            }
            other => panic!("unexpected credentials result: {other:?}"),
        }

        let finalized = engine
            .execute(RegistrationCommand::Finalize)
            .expect("finalize should pass");
        match finalized {
            RegistrationExecutionResult::Completed(artifact) => {
                assert_eq!(artifact.host_id, "host-a");
                assert_eq!(artifact.rp_regist_key.len(), 32);
                assert_eq!(artifact.rp_key.len(), 32);
                assert_eq!(artifact.rp_key_type, 5);
                assert_eq!(artifact.server_mac.len(), 12);
            }
            other => panic!("unexpected finalize result: {other:?}"),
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
        ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError>
        {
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

    #[test]
    fn stateful_engine_finalize_should_use_transport_request_context() {
        let transport = RecordingTransport::default();
        let calls = Arc::clone(&transport.calls);
        let engine = StatefulRegistrationEngine::new_with_dependencies(
            Box::new(super::PlaceholderRegistrationCryptoProvider),
            Box::new(transport),
        );
        engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect("pin should pass");
        engine
            .execute(RegistrationCommand::SubmitCredentials {
                payload: "cred-payload".to_string(),
            })
            .expect("credentials should pass");
        engine
            .execute(RegistrationCommand::Finalize)
            .expect("finalize should pass");
        let guard = calls.lock().expect("transport calls should be available");
        assert_eq!(guard.len(), 1);
        let request = &guard[0];
        assert_eq!(request.host_id, "host-a");
        assert_eq!(request.host_address, "192.168.1.2");
        assert_eq!(request.credentials_payload, "cred-payload");
        assert!(request
            .request_header
            .contains("POST /sie/ps5/rp/sess/rgst"));
        assert!(!request.encrypted_request_payload_bytes.is_empty());
    }

    #[test]
    fn parse_lan_response_artifact_should_extract_required_headers() {
        let artifact = super::parse_lan_response_artifact(
            "host-z",
            app_core::HostPlatform::Ps5,
            &super::RegistrationResponseEnvelope {
                status_code: 200,
                headers: vec![
                    super::RegistrationHeader {
                        key: "PS5-RegistKey".to_string(),
                        value: "00112233".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-KeyType".to_string(),
                        value: "7".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-Key".to_string(),
                        value: "445566778899aabbccddeeff00112233".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "PS5-Mac".to_string(),
                        value: "aabbccddeeff".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "PS5-Nickname".to_string(),
                        value: "Living Room PS5".to_string(),
                    },
                ],
            },
        )
        .expect("parse should succeed");

        assert_eq!(artifact.host_id, "host-z");
        assert_eq!(artifact.rp_regist_key, "00112233");
        assert_eq!(artifact.rp_key, "445566778899aabbccddeeff00112233");
        assert_eq!(artifact.rp_key_type, 7);
        assert_eq!(artifact.server_mac, "aabbccddeeff");
        assert_eq!(artifact.server_nickname.as_deref(), Some("Living Room PS5"));
    }

    #[test]
    fn parse_lan_response_artifact_should_fail_when_required_headers_missing() {
        let err = super::parse_lan_response_artifact(
            "host-z",
            app_core::HostPlatform::Ps5,
            &super::RegistrationResponseEnvelope {
                status_code: 200,
                headers: vec![super::RegistrationHeader {
                    key: "RP-KeyType".to_string(),
                    value: "7".to_string(),
                }],
            },
        )
        .expect_err("missing headers should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn parse_lan_response_artifact_should_fail_on_invalid_hex() {
        let err = super::parse_lan_response_artifact(
            "host-z",
            app_core::HostPlatform::Ps5,
            &super::RegistrationResponseEnvelope {
                status_code: 200,
                headers: vec![
                    super::RegistrationHeader {
                        key: "PS5-RegistKey".to_string(),
                        value: "0011zz33".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-KeyType".to_string(),
                        value: "7".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-Key".to_string(),
                        value: "445566778899aabbccddeeff00112233".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "PS5-Mac".to_string(),
                        value: "aabbccddeeff".to_string(),
                    },
                ],
            },
        )
        .expect_err("invalid hex should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn parse_lan_response_artifact_should_fail_on_invalid_length() {
        let err = super::parse_lan_response_artifact(
            "host-z",
            app_core::HostPlatform::Ps5,
            &super::RegistrationResponseEnvelope {
                status_code: 200,
                headers: vec![
                    super::RegistrationHeader {
                        key: "PS5-RegistKey".to_string(),
                        value: "00112233".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-KeyType".to_string(),
                        value: "7".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "RP-Key".to_string(),
                        value: "44556677".to_string(),
                    },
                    super::RegistrationHeader {
                        key: "PS5-Mac".to_string(),
                        value: "aabbcc".to_string(),
                    },
                ],
            },
        )
        .expect_err("invalid length should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn placeholder_crypto_provider_should_encrypt_payload() {
        let provider = super::PlaceholderRegistrationCryptoProvider;
        let output = provider
            .encrypt_prepare(&super::LanPrepareCryptoInput {
                plan_id: "plan-x".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                inner_header: "Client-Type: Windows\r\n".to_string(),
                payload_bytes: b"hello-registration".to_vec(),
                counter: 1,
            })
            .expect("provider should succeed");

        assert_eq!(output.metadata.scheme, "psengine-reg-frame-v1");
        assert_eq!(output.metadata.counter, 1);
        assert_eq!(output.metadata.nonce_hex.len(), 24);
        assert_eq!(output.metadata.tag_hex.len(), 32);
        assert_ne!(output.encrypted_payload_bytes, b"hello-registration");

        let decrypted = provider
            .decrypt_finalize(&super::LanFinalizeCryptoInput {
                plan_id: "plan-x".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                encrypted_payload_bytes: output.encrypted_payload_bytes.clone(),
                expected_counter: 1,
            })
            .expect("decrypt should succeed");
        assert_eq!(decrypted.decrypted_payload_bytes, b"hello-registration");
    }

    #[test]
    fn placeholder_crypto_provider_should_reject_invalid_input() {
        let provider = super::PlaceholderRegistrationCryptoProvider;
        let err = provider
            .encrypt_prepare(&super::LanPrepareCryptoInput {
                plan_id: "plan-x".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                inner_header: " ".to_string(),
                payload_bytes: b"hello-registration".to_vec(),
                counter: 0,
            })
            .expect_err("invalid input should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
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

    #[test]
    fn build_lan_prepare_should_use_crypto_provider_output() {
        let prepared = super::build_lan_prepare_with_provider(
            &draft(),
            "plan-unit-test",
            &FixedCryptoProvider,
        )
        .expect("prepare should succeed");

        assert_eq!(prepared.encrypted_payload_bytes, vec![1, 2, 3, 4]);
        assert_eq!(prepared.encryption_placeholder.scheme, "test-provider");
        assert_eq!(prepared.encryption_placeholder.counter, 99);
        assert_eq!(
            prepared.encryption_placeholder.nonce_hex,
            "00112233445566778899aabb"
        );
        assert_eq!(
            prepared.encryption_placeholder.tag_hex,
            "00112233445566778899aabbccddeeff"
        );
    }

    #[test]
    fn decrypt_finalize_should_fail_on_invalid_magic() {
        let provider = super::PlaceholderRegistrationCryptoProvider;
        let mut encrypted = provider
            .encrypt_prepare(&super::LanPrepareCryptoInput {
                plan_id: "plan-x".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                inner_header: "Client-Type: Windows\r\n".to_string(),
                payload_bytes: b"hello-registration".to_vec(),
                counter: 1,
            })
            .expect("encrypt should pass")
            .encrypted_payload_bytes;
        encrypted[0] = b'X';

        let err = provider
            .decrypt_finalize(&super::LanFinalizeCryptoInput {
                plan_id: "plan-x".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                encrypted_payload_bytes: encrypted,
                expected_counter: 1,
            })
            .expect_err("invalid magic should fail");
        assert!(err
            .to_string()
            .contains("invalid registration crypto frame magic"));
    }

    #[test]
    fn decrypt_finalize_should_fail_on_truncated_frame() {
        let provider = super::PlaceholderRegistrationCryptoProvider;
        let encrypted = provider
            .encrypt_prepare(&super::LanPrepareCryptoInput {
                plan_id: "plan-trunc".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                inner_header: "Client-Type: Windows\r\n".to_string(),
                payload_bytes: b"hello-registration".to_vec(),
                counter: 1,
            })
            .expect("encrypt should pass");
        let mut truncated = encrypted.encrypted_payload_bytes;
        truncated.truncate(truncated.len() - 5);
        let err = provider
            .decrypt_finalize(&super::LanFinalizeCryptoInput {
                plan_id: "plan-trunc".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                encrypted_payload_bytes: truncated,
                expected_counter: 1,
            })
            .expect_err("truncated frame should fail");
        assert!(err.to_string().contains("truncated"));
    }

    #[test]
    fn decrypt_finalize_should_fail_on_tag_mismatch() {
        let provider = super::PlaceholderRegistrationCryptoProvider;
        let mut encrypted = provider
            .encrypt_prepare(&super::LanPrepareCryptoInput {
                plan_id: "plan-tag".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                inner_header: "Client-Type: Windows\r\n".to_string(),
                payload_bytes: b"hello-registration".to_vec(),
                counter: 1,
            })
            .expect("encrypt should pass")
            .encrypted_payload_bytes;
        let last = encrypted.len() - 1;
        encrypted[last] ^= 0x7f;

        let err = provider
            .decrypt_finalize(&super::LanFinalizeCryptoInput {
                plan_id: "plan-tag".to_string(),
                request_path: "/sie/ps5/rp/sess/rgst".to_string(),
                encrypted_payload_bytes: encrypted,
                expected_counter: 1,
            })
            .expect_err("tag mismatch should fail");
        assert!(err.to_string().contains("tag mismatch"));
    }

    struct EmptyResponseTransport;

    impl super::RegistrationTransport for EmptyResponseTransport {
        fn exchange(
            &self,
            _request: &super::RegistrationTransportRequest,
        ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError>
        {
            Ok(super::RegistrationTransportResponse {
                status_code: 200,
                response_headers: Vec::new(),
                encrypted_response_payload_bytes: Vec::new(),
                response_counter: 2,
            })
        }
    }

    #[test]
    fn stateful_engine_finalize_should_fail_when_transport_response_invalid() {
        let engine = StatefulRegistrationEngine::new_with_dependencies(
            Box::new(super::PlaceholderRegistrationCryptoProvider),
            Box::new(EmptyResponseTransport),
        );
        engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect("pin should pass");
        engine
            .execute(RegistrationCommand::SubmitCredentials {
                payload: "cred".to_string(),
            })
            .expect("credentials should pass");
        let err = engine
            .execute(RegistrationCommand::Finalize)
            .expect_err("invalid transport response should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    struct NonSuccessStatusTransport;

    impl super::RegistrationTransport for NonSuccessStatusTransport {
        fn exchange(
            &self,
            _request: &super::RegistrationTransportRequest,
        ) -> Result<super::RegistrationTransportResponse, super::RegistrationProtocolError>
        {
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

    #[test]
    fn stateful_engine_finalize_should_fail_when_transport_status_not_success() {
        let engine = StatefulRegistrationEngine::new_with_dependencies(
            Box::new(super::PlaceholderRegistrationCryptoProvider),
            Box::new(NonSuccessStatusTransport),
        );
        engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect("pin should pass");
        engine
            .execute(RegistrationCommand::SubmitCredentials {
                payload: "cred".to_string(),
            })
            .expect("credentials should pass");
        let err = engine
            .execute(RegistrationCommand::Finalize)
            .expect_err("non-success status should fail");
        match err {
            super::RegistrationProtocolError::TransportRejected {
                status_code,
                application_reason,
                message,
            } => {
                assert_eq!(status_code, 503);
                assert_eq!(application_reason.as_deref(), Some("0x80108b00"));
                assert!(message.contains("unexpected status"));
            }
            other => panic!("unexpected error: {other:?}"),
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

    #[test]
    fn stateful_engine_finalize_should_fail_when_decrypted_header_invalid() {
        let engine = super::StatefulRegistrationEngine::new_with_crypto_provider(Box::new(
            InvalidHeaderCryptoProvider,
        ));
        engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect("pin should pass");
        engine
            .execute(RegistrationCommand::SubmitCredentials {
                payload: "cred".to_string(),
            })
            .expect("credentials should pass");
        let err = engine
            .execute(RegistrationCommand::Finalize)
            .expect_err("invalid decrypted header should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn parse_response_envelope_from_header_text_should_succeed() {
        let text = "HTTP/1.1 200 OK\r\nPS5-RegistKey: 00112233\r\nRP-KeyType: 7\r\nRP-Key: 445566778899aabbccddeeff00112233\r\nPS5-Mac: aabbccddeeff\r\n\r\n";
        let envelope =
            super::parse_response_envelope_from_header_text(text).expect("parse should succeed");
        assert_eq!(envelope.status_code, 200);
        assert_eq!(envelope.headers.len(), 4);
        assert_eq!(envelope.headers[0].key, "PS5-RegistKey");
        assert_eq!(envelope.headers[0].value, "00112233");
    }

    #[test]
    fn parse_response_envelope_from_header_text_should_fail_on_invalid_status() {
        let err = super::parse_response_envelope_from_header_text(
            "HTTP/1.1 ???\r\nPS5-RegistKey: 00112233\r\n\r\n",
        )
        .expect_err("parse should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn parse_response_envelope_from_header_text_should_fail_on_invalid_header_line() {
        let err = super::parse_response_envelope_from_header_text(
            "HTTP/1.1 200 OK\r\nPS5-RegistKey 00112233\r\n\r\n",
        )
        .expect_err("parse should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidInput(_)
        ));
    }

    #[test]
    fn stateful_engine_should_reject_out_of_order_commands() {
        let engine = StatefulRegistrationEngine::new();
        let err = engine
            .execute(RegistrationCommand::SubmitPin {
                pin: "1234".to_string(),
            })
            .expect_err("submit pin before prepare should fail");
        assert!(matches!(
            err,
            super::RegistrationProtocolError::InvalidPhase(_)
        ));
    }

    #[test]
    fn stateful_engine_should_allow_cancel_and_restart() {
        let engine = StatefulRegistrationEngine::new();
        engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should pass");
        let cancelled = engine
            .execute(RegistrationCommand::Cancel)
            .expect("cancel should pass");
        match cancelled {
            RegistrationExecutionResult::Cancelled(snapshot) => {
                assert_eq!(snapshot.phase, app_core::RegistrationPhase::Cancelled);
            }
            other => panic!("unexpected cancel result: {other:?}"),
        }

        let second_prepare = engine
            .execute(RegistrationCommand::Prepare { draft: draft() })
            .expect("prepare should still work after cancel");
        assert!(matches!(
            second_prepare,
            RegistrationExecutionResult::Prepared(_)
        ));
    }
}
