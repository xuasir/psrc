use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum HostsCommand {
    ListHosts,
    GetById {
        host_id: String,
    },
    UpsertManual {
        draft: app_core::ManualHostDraft,
    },
    IngestDiscoverySnapshot {
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    },
    Delete {
        host_id: String,
    },
    UpdateDiscoveryStatus {
        status: app_core::HostDiscoveryStatus,
    },
    GetDiscoveryStatus,
}

pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app_handle: AppHandle,
) -> AppResult<Value> {
    let state = app_handle.state::<crate::shell::state::AppState>();
    let service = state.hosts.clone();

    let json_cmd = match params {
        Some(params) => json!({ "method": method, "params": params }),
        None => json!({ "method": method }),
    };

    let command: HostsCommand = serde_json::from_value(json_cmd).map_err(|error| {
        AppError::InvalidParams(format!("Invalid hosts command params: {error}"))
    })?;

    match command {
        HostsCommand::ListHosts => Ok(serde_json::to_value(service.list_hosts())?),
        HostsCommand::GetById { host_id } => {
            Ok(serde_json::to_value(service.get_host_by_id(&host_id)?)?)
        }
        HostsCommand::UpsertManual { draft } => {
            Ok(serde_json::to_value(service.upsert_manual_host(draft)?)?)
        }
        HostsCommand::IngestDiscoverySnapshot { hosts, scanned_at } => Ok(serde_json::to_value(
            service.ingest_discovery_snapshot(hosts, scanned_at)?,
        )?),
        HostsCommand::Delete { host_id } => {
            service.delete_host(&host_id)?;
            Ok(json!({ "deleted": true }))
        }
        HostsCommand::UpdateDiscoveryStatus { status } => Ok(serde_json::to_value(
            service.update_discovery_status(status)?,
        )?),
        HostsCommand::GetDiscoveryStatus => {
            Ok(serde_json::to_value(service.get_discovery_status())?)
        }
    }
}
