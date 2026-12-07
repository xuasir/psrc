mod adapter;
mod credentials;
pub mod remote;
mod service;
pub use credentials::{CredentialBackedRegistrationSink, RegistrationCredentialStore};

pub use adapter::{
    HostValidatingSessionAdapter, NoopRegistrationRecordSink, RegistrationRecordSink,
    SessionAdapter, SessionAdapterExt, SessionHostResolver, StubSessionAdapter,
};
pub use service::SessionService;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("Session domain unavailable")]
    Unavailable,
    #[error("Host not found: {0}")]
    HostNotFound(String),
    #[error("Invalid operation: {0}")]
    InvalidOperation(String),
    #[error("主机准备需要完成：{0:?}")]
    PreparationRequired(Vec<psengine_registry::HostPreparationRequirement>),
    #[error("配对已取消")]
    RegistrationCancelled,
    #[error("配对超时")]
    RegistrationTimeout,
    #[error("配对网络失败：{0}")]
    RegistrationNetwork(String),
    #[error("配对响应无效：{0}")]
    RegistrationInvalidResponse(String),
    #[error("配对保存失败：{0}")]
    RegistrationStorage(String),
    #[error(
        "Registration rejected by host (status={status_code}, reason={application_reason:?}): {message}"
    )]
    RegistrationRejected {
        status_code: u16,
        application_reason: Option<String>,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSignalInput {
    LoginPinRequested { pin_incorrect: bool },
    Authenticated,
    TransportInterrupted { reason: String },
    TransportRestored,
    Disconnected { reason: Option<String> },
}

#[cfg(test)]
mod tests;
