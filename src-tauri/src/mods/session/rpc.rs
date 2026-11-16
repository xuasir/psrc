use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum SessionCommand {
    GetSnapshot,
    SelectHost {
        host_id: Option<String>,
    },
    StartRegistration {
        host_id: String,
    },
    SubmitRegistrationPin {
        pin: String,
    },
    SubmitRegistrationCredentials {
        payload: String,
    },
    FinalizeRegistration,
    SubmitControlLoginPin {
        pin: String,
    },
    ApplyControlSignal {
        signal_type: String,
        pin_incorrect: Option<bool>,
        reason: Option<String>,
    },
    PollControlSignal,
    ReportTransportInterruption {
        reason: String,
    },
    ResumeSession,
    CancelRegistration,
    Connect {
        host_id: String,
    },
    Disconnect,
}

pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app_handle: AppHandle,
) -> AppResult<Value> {
    let state = app_handle.state::<crate::shell::state::AppState>();
    let service = state.session.clone();

    let json_cmd = match params {
        Some(params) => json!({ "method": method, "params": params }),
        None => json!({ "method": method }),
    };

    let command: SessionCommand = serde_json::from_value(json_cmd).map_err(|error| {
        AppError::InvalidParams(format!("Invalid session command params: {error}"))
    })?;

    match command {
        SessionCommand::GetSnapshot => Ok(serde_json::to_value(service.get_snapshot())?),
        SessionCommand::SelectHost { host_id } => {
            Ok(serde_json::to_value(service.select_host(host_id)?)?)
        }
        SessionCommand::StartRegistration { host_id } => {
            Ok(serde_json::to_value(service.start_registration(host_id)?)?)
        }
        SessionCommand::SubmitRegistrationPin { pin } => {
            Ok(serde_json::to_value(service.submit_registration_pin(pin)?)?)
        }
        SessionCommand::SubmitRegistrationCredentials { payload } => Ok(serde_json::to_value(
            service.submit_registration_credentials(payload)?,
        )?),
        SessionCommand::FinalizeRegistration => {
            Ok(serde_json::to_value(service.finalize_registration()?)?)
        }
        SessionCommand::SubmitControlLoginPin { pin } => Ok(serde_json::to_value(
            service.submit_control_login_pin(pin)?,
        )?),
        SessionCommand::ApplyControlSignal {
            signal_type,
            pin_incorrect,
            reason,
        } => Ok(serde_json::to_value(service.apply_control_signal(
            signal_type,
            pin_incorrect,
            reason,
        )?)?),
        SessionCommand::PollControlSignal => {
            Ok(serde_json::to_value(service.poll_control_signal()?)?)
        }
        SessionCommand::ReportTransportInterruption { reason } => Ok(serde_json::to_value(
            service.report_transport_interruption(reason)?,
        )?),
        SessionCommand::ResumeSession => Ok(serde_json::to_value(service.resume_session()?)?),
        SessionCommand::CancelRegistration => {
            Ok(serde_json::to_value(service.cancel_registration()?)?)
        }
        SessionCommand::Connect { host_id } => Ok(serde_json::to_value(service.connect(host_id)?)?),
        SessionCommand::Disconnect => Ok(serde_json::to_value(service.disconnect()?)?),
    }
}
