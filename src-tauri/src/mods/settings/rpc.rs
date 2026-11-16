use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum SettingsCommand {
    GetSnapshot,
}

pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app_handle: AppHandle,
) -> AppResult<Value> {
    let state = app_handle.state::<crate::shell::state::AppState>();
    let service = state.settings.clone();

    let json_cmd = match params {
        Some(params) => json!({ "method": method, "params": params }),
        None => json!({ "method": method }),
    };

    let command: SettingsCommand = serde_json::from_value(json_cmd).map_err(|error| {
        AppError::InvalidParams(format!("Invalid settings command params: {error}"))
    })?;

    match command {
        SettingsCommand::GetSnapshot => Ok(serde_json::to_value(service.get_snapshot())?),
    }
}
