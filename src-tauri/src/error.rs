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
}

impl AppError {
    pub fn code(&self) -> &str {
        match self {
            AppError::Internal(_) => "APP_INTERNAL",
            AppError::InvalidParams(_) => "APP_INVALID_PARAMS",
            AppError::Json(_) => "APP_JSON_ERROR",
            AppError::Tauri(_) => "TAURI_ERROR",
        }
    }

    pub fn details(&self) -> Option<&serde_json::Value> {
        None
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
