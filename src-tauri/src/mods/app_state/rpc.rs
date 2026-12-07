use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Debug, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum AppCommand {
    GetVersion,
    ConfirmExit { put_to_sleep: bool },
    GetIdentity,
    Ping { message: String },
    ExportDiagnostics,
    GetLogStatus,
    OpenLogsDirectory,
    RecordFrontendEvent { event: String },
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
        AppCommand::ConfirmExit { put_to_sleep } => {
            let playback = state.session.playback_snapshot();
            if !matches!(
                playback.phase,
                crate::mods::session::player::PlaybackPhase::Idle
                    | crate::mods::session::player::PlaybackPhase::Failed
                    | crate::mods::session::player::PlaybackPhase::Ended
            ) {
                state
                    .session
                    .player_action(
                        playback.generation,
                        crate::mods::session::player::PlayerAction::Stop { put_to_sleep },
                    )
                    .await?;
            }
            state
                .exit_approved
                .store(true, std::sync::atomic::Ordering::Release);
            app_handle.exit(0);
            Ok(json!({}))
        }
        AppCommand::GetVersion => Ok(json!(service.get_version())),
        AppCommand::GetIdentity => Ok(serde_json::to_value(service.get_identity())?),
        AppCommand::Ping { message } => Ok(serde_json::to_value(service.ping(&message))?),
        AppCommand::ExportDiagnostics => {
            tauri::async_runtime::spawn_blocking(crate::shell::runtime_logs::flush)
                .await
                .map_err(|_| AppError::Internal("日志刷新任务结束异常".into()))?
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let playback = state.session.playback_snapshot();
            // 导出明确的诊断白名单，授权凭据和配对材料继续留在系统存储。
            let report = json!({
                "version": service.get_version(), "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
                "at": chrono::Utc::now().to_rfc3339(), "phase": playback.phase,
                "generation": playback.generation, "route": playback.route,
                "config": playback.config, "statistics": playback.statistics, "counters": playback.counters,
                "rttMs": playback.rtt_ms, "bitrateKbps": playback.bitrate_kbps,
                "droppedPackets": playback.dropped_packets, "operations": crate::shell::diagnostics::snapshot(),
                "runtimeLogs":crate::shell::runtime_logs::status(),
            });
            let directory = app_handle
                .path()
                .download_dir()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let path = directory.join(format!(
                "PSRC-diagnostics-{}.json",
                chrono::Utc::now().format("%Y%m%d-%H%M%S-%f")
            ));
            crate::shell::storage::save_json(&path, &report)?;
            Ok(json!({"path": path.to_string_lossy()}))
        }
        AppCommand::GetLogStatus => Ok(serde_json::to_value(crate::shell::runtime_logs::status())?),
        AppCommand::OpenLogsDirectory => {
            crate::shell::runtime_logs::open_directory(&app_handle)?;
            Ok(json!({}))
        }
        AppCommand::RecordFrontendEvent { event } => {
            crate::shell::runtime_logs::frontend(&event)?;
            Ok(json!({}))
        }
    }
}
