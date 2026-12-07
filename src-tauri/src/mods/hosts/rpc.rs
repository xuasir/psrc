use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostsCommand {
    GetLibrary,
    ValidateAddress {
        address: String,
    },
    StageManual {
        draft: app_core::ManualHostDraft,
    },
    SaveHost {
        host_id: String,
        associate_with: Option<String>,
    },
    DiscardStaged {
        host_id: String,
    },
    GetDiscoveryError,
    GetPreferences,
    UpdatePreferences {
        host_id: String,
        preferences: app_hosts::HostPreferences,
    },
    GetPinStatus {
        host_id: String,
    },
    SavePin {
        host_id: String,
        pin: String,
    },
    ClearPin {
        host_id: String,
    },
    ListHosts,
    GetById {
        host_id: String,
    },
    UpsertManual {
        draft: app_core::ManualHostDraft,
    },
    IngestDiscoverySnapshot {
        generation: u64,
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
    WakeHost {
        host_id: String,
    },
    ProbeReady {
        host_id: String,
    },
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
        HostsCommand::GetLibrary => Ok(serde_json::to_value(service.library())?),
        HostsCommand::ValidateAddress { address } => {
            let address = app_core::HostAddress::parse(&address)
                .map_err(|e| AppError::InvalidParams(e.to_string()))?;
            Ok(json!(address.as_str()))
        }
        HostsCommand::StageManual { draft } => {
            Ok(serde_json::to_value(service.stage_manual_host(draft)?)?)
        }
        HostsCommand::SaveHost {
            host_id,
            associate_with,
        } => {
            if state.session.remote_pairing_active()
                || state.session.get_snapshot().phase == app_core::SessionPhase::Registering
            {
                return Err(AppError::InvalidParams("请完成或取消配对后保存主机".into()));
            }
            Ok(serde_json::to_value(
                service.save_host(&host_id, associate_with.as_deref())?,
            )?)
        }
        HostsCommand::DiscardStaged { host_id } => {
            if state.session.remote_pairing_active()
                || state.session.get_snapshot().phase == app_core::SessionPhase::Registering
            {
                return Err(AppError::InvalidParams("请完成或取消配对后清理草稿".into()));
            }
            service.discard_staged_host(&host_id)?;
            Ok(json!({ "discarded": true }))
        }
        HostsCommand::GetDiscoveryError => Ok(serde_json::to_value(service.discovery_error())?),
        HostsCommand::GetPreferences => Ok(serde_json::to_value(service.preferences())?),
        HostsCommand::UpdatePreferences {
            host_id,
            preferences,
        } => {
            service.update_preferences(&host_id, preferences)?;
            Ok(serde_json::to_value(service.preferences())?)
        }
        HostsCommand::GetPinStatus { host_id } => {
            service.get_host_by_id(&host_id)?;
            Ok(json!({ "saved": super::pin::read(&host_id)?.is_some() }))
        }
        HostsCommand::SavePin { host_id, pin } => {
            let pin = zeroize::Zeroizing::new(pin);
            service.get_host_by_id(&host_id)?;
            super::pin::write(&host_id, &pin)?;
            Ok(json!({ "saved": true }))
        }
        HostsCommand::ClearPin { host_id } => {
            service.get_host_by_id(&host_id)?;
            super::pin::remove(&host_id)?;
            Ok(json!({ "saved": false }))
        }
        HostsCommand::ListHosts => Ok(serde_json::to_value(service.list_hosts())?),
        HostsCommand::GetById { host_id } => {
            Ok(serde_json::to_value(service.get_host_by_id(&host_id)?)?)
        }
        HostsCommand::UpsertManual { draft } => {
            Ok(serde_json::to_value(service.upsert_manual_host(draft)?)?)
        }
        HostsCommand::IngestDiscoverySnapshot {
            generation,
            hosts,
            scanned_at,
        } => Ok(serde_json::to_value(
            service.ingest_discovery_snapshot(generation, hosts, scanned_at)?,
        )?),
        HostsCommand::Delete { host_id } => {
            if state.session.remote_pairing_active()
                && state
                    .session
                    .remote_pairing_snapshot()
                    .is_some_and(|pairing| pairing.host_id == host_id)
            {
                return Err(AppError::InvalidParams(
                    "请完成或取消此主机自动配对后删除记录".into(),
                ));
            }
            let playback = state.session.playback_snapshot();
            if playback.host_id.as_deref() == Some(&host_id)
                && !matches!(
                    playback.phase,
                    crate::mods::session::player::PlaybackPhase::Idle
                        | crate::mods::session::player::PlaybackPhase::Failed
                        | crate::mods::session::player::PlaybackPhase::Ended
                )
            {
                return Err(AppError::InvalidParams("请结束此主机串流后删除记录".into()));
            }
            service.delete_host(&host_id)?;
            Ok(json!({ "deleted": true }))
        }
        HostsCommand::UpdateDiscoveryStatus { status } => Ok(serde_json::to_value(
            service.update_discovery_status(status)?,
        )?),
        HostsCommand::GetDiscoveryStatus => {
            Ok(serde_json::to_value(service.get_discovery_status())?)
        }
        HostsCommand::WakeHost { host_id } => {
            let result = tauri::async_runtime::spawn_blocking(move || service.wake_host(host_id))
                .await
                .map_err(|error| AppError::Internal(format!("唤醒后台任务失败：{error}")))??;
            Ok(serde_json::to_value(result)?)
        }
        HostsCommand::ProbeReady { host_id } => {
            let ready = tauri::async_runtime::spawn_blocking(move || service.probe_ready(host_id))
                .await
                .map_err(|error| AppError::Internal(format!("就绪确认后台任务失败：{error}")))??;
            Ok(json!(ready))
        }
    }
}
