use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    pub profile: crate::RegistrationProtocolProfile,
    #[serde(default = "default_registration_port")]
    pub registration_port: u16,
    #[serde(default = "default_registration_port")]
    pub session_port: u16,
    #[serde(default)]
    pub account_kind: crate::RegistrationAccountKind,
}

fn default_registration_port() -> u16 {
    9295
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationMode {
    LanPin,
    PsnAuto,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationHeader {
    pub key: String,
    pub value: String,
}

impl std::fmt::Debug for RegistrationHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistrationHeader")
            .field("key", &self.key)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

impl Drop for RegistrationHeader {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.value);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationResponseEnvelope {
    pub status_code: u16,
    pub headers: Vec<RegistrationHeader>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LanPrepareCryptoInput {
    pub plan_id: String,
    pub request_path: String,
    pub inner_header: String,
    pub payload_bytes: Vec<u8>,
    pub counter: u64,
    pub profile: crate::RegistrationProtocolProfile,
    pub pin: crate::PairingPin,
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
    #[serde(default)]
    pub target: Option<app_core::HostRegistrationTarget>,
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
    #[error("注册操作已取消")]
    Cancelled,
    #[error("注册操作超时")]
    Timeout,
    #[error("注册网络失败：{0}")]
    Network(String),
    #[error("注册响应无效：{0}")]
    InvalidResponse(String),
}

impl RegistrationProtocolError {
    pub(crate) fn response_error(self) -> Self {
        match self {
            Self::InvalidInput(message) => Self::InvalidResponse(message),
            other => other,
        }
    }
}

pub trait RegistrationEngine: Send + Sync {
    fn execute(
        &self,
        command: RegistrationCommand,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError>;
    fn request_cancel(&self) {}
    fn cancellation_token(&self) -> Option<app_core::CancellationToken> {
        None
    }
}

impl<T: RegistrationEngine + ?Sized> RegistrationEngine for std::sync::Arc<T> {
    fn execute(
        &self,
        command: RegistrationCommand,
    ) -> Result<RegistrationExecutionResult, RegistrationProtocolError> {
        (**self).execute(command)
    }
    fn request_cancel(&self) {
        (**self).request_cancel();
    }
    fn cancellation_token(&self) -> Option<app_core::CancellationToken> {
        (**self).cancellation_token()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RegistrationTransportRequest {
    pub plan_id: String,
    pub host_id: String,
    pub host_address: String,
    pub request_path: String,
    pub request_header: String,
    pub encrypted_request_payload_bytes: Vec<u8>,
    pub platform_metadata: LanPlatformMetadata,
    pub registration_port: u16,
    pub local_address: Option<String>,
}

impl std::fmt::Debug for RegistrationRequestDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistrationRequestDraft")
            .field("host_id", &self.host_id)
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for RegistrationCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Prepare { draft } => f.debug_tuple("Prepare").field(draft).finish(),
            Self::SubmitPin { .. } => f.write_str("SubmitPin([REDACTED])"),
            Self::SubmitCredentials { .. } => f.write_str("SubmitCredentials([REDACTED])"),
            Self::Finalize => f.write_str("Finalize"),
            Self::Cancel => f.write_str("Cancel"),
        }
    }
}

macro_rules! redacted_debug {
    ($($name:ident),*) => { $(
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($name), "([REDACTED])"))
            }
        }
    )* };
}
redacted_debug!(
    LanPreparedRequest,
    LanPrepareCryptoInput,
    RegistrationTransportRequest
);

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
    fn exchange_cancellable(
        &self,
        request: &RegistrationTransportRequest,
        cancellation: &app_core::CancellationToken,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        if cancellation.is_cancelled() {
            return Err(RegistrationProtocolError::Cancelled);
        }
        let response = self.exchange(request)?;
        if cancellation.is_cancelled() {
            return Err(RegistrationProtocolError::Cancelled);
        }
        Ok(response)
    }
}

pub trait RegistrationCryptoProvider: Send + Sync {
    fn discard_context(&self, _plan_id: &str) {}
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
