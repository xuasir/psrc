use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Internal error: {0}")]
    Internal(String),

    #[error("Invalid parameters: {0}")]
    InvalidParams(String),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Tauri error: {0}")]
    Tauri(#[from] tauri::Error),

    #[error("Resource not found: {0}")]
    NotFound(String),
    #[error("{message}")]
    RemotePairingFailure {
        kind: &'static str,
        message: String,
        psn_failure: Option<psengine_remote::signaling::PsnRequestFailure>,
    },
    #[error("注册失败（{kind}）：{message}")]
    RegistrationFailure { kind: String, message: String },
    #[error(
        "Registration rejected by host (status={status_code}, reason={application_reason:?}): {message}"
    )]
    RegistrationRejected {
        status_code: u16,
        application_reason: Option<String>,
        message: String,
    },
}

impl AppError {
    pub fn code(&self) -> &str {
        match self {
            AppError::Internal(_) => "APP_INTERNAL",
            AppError::InvalidParams(_) => "APP_INVALID_PARAMS",
            AppError::Json(_) => "APP_JSON_ERROR",
            AppError::Tauri(_) => "TAURI_ERROR",
            AppError::NotFound(_) => "APP_NOT_FOUND",
            AppError::RemotePairingFailure { .. } => "APP_REMOTE_PAIRING_FAILURE",
            AppError::RegistrationFailure { .. } => "APP_REGISTRATION_FAILURE",
            AppError::RegistrationRejected { .. } => "APP_REGISTRATION_REJECTED",
        }
    }

    pub fn details(&self) -> Option<serde_json::Value> {
        match self {
            AppError::RemotePairingFailure {
                kind, psn_failure, ..
            } => Some(serde_json::json!({ "kind": kind, "psnFailure": psn_failure })),
            AppError::RegistrationFailure { kind, .. } => Some(serde_json::json!({ "kind": kind })),
            AppError::RegistrationRejected {
                status_code,
                application_reason,
                ..
            } => Some(serde_json::json!({
                "statusCode": status_code,
                "applicationReason": application_reason,
            })),
            _ => None,
        }
    }
}

pub type AppResult<T> = Result<T, AppError>;

impl From<String> for AppError {
    fn from(value: String) -> Self {
        Self::Internal(value)
    }
}

impl From<&str> for AppError {
    fn from(value: &str) -> Self {
        Self::Internal(value.to_string())
    }
}
