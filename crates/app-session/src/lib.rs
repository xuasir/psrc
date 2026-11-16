mod adapter;
mod service;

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
#[cfg(test)]
mod tests;
