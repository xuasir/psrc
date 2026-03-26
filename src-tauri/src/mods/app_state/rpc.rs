use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum AppCommand {
    GetVersion,
    GetIdentity,
    Ping { message: String },
}

pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app_handle: AppHandle,
) -> AppResult<Value> {
    let state = app_handle.state::<crate::shell::state::AppState>();
    let service = state.app_state.clone();

    let json_cmd = match params {
        Some(params) => json!({ "method": method, "params": params }),
        None => json!({ "method": method }),
    };

    let command: AppCommand = serde_json::from_value(json_cmd)
        .map_err(|error| AppError::InvalidParams(format!("Invalid app command params: {error}")))?;

    match command {
        AppCommand::GetVersion => Ok(json!(service.get_version())),
        AppCommand::GetIdentity => Ok(serde_json::to_value(service.get_identity())?),
        AppCommand::Ping { message } => Ok(serde_json::to_value(service.ping(&message))?),
    }
}
