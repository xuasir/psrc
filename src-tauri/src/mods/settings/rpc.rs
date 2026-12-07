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
pub enum SettingsCommand {
    GetSnapshot,
    Update {
        settings: app_core::SettingsSnapshot,
    },
    GetAudioDevices,
    GetProfiles,
    GetProfileConfig {
        target: String,
    },
    UpdateProfileConfig {
        target: String,
        config: crate::mods::session::player::PlayerConfig,
        warning: u32,
        stats: bool,
    },
    UpdateProfiles {
        profiles: super::profiles::ProfilesSnapshot,
    },
    CreateProfile {
        name: String,
    },
    SelectProfile {
        id: String,
    },
    DeleteProfile {
        id: String,
    },
    ExportSettings,
    ImportSettings {
        json: String,
    },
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
    let playback = state.session.playback_snapshot();
    let active = !matches!(
        playback.phase,
        crate::mods::session::player::PlaybackPhase::Idle
            | crate::mods::session::player::PlaybackPhase::Failed
            | crate::mods::session::player::PlaybackPhase::Ended
    );
    if active
        && matches!(
            command,
            SettingsCommand::CreateProfile { .. }
                | SettingsCommand::SelectProfile { .. }
                | SettingsCommand::DeleteProfile { .. }
                | SettingsCommand::UpdateProfiles { .. }
                | SettingsCommand::ImportSettings { .. }
        )
    {
        return Err(AppError::InvalidParams("请结束串流后管理配置档案".into()));
    }
    if state.session.remote_pairing_active()
        && matches!(command, SettingsCommand::ImportSettings { .. })
    {
        return Err(AppError::InvalidParams(
            "请完成或取消自动配对后导入配置".into(),
        ));
    }

    match command {
        SettingsCommand::GetProfiles => Ok(serde_json::to_value(service.get_profiles())?),
        SettingsCommand::GetProfileConfig { target } => Ok(serde_json::to_value(
            service.get_profiles().active().player_config(&target)?,
        )?),
        SettingsCommand::UpdateProfileConfig {
            target,
            config,
            warning,
            stats,
        } => Ok(serde_json::to_value(
            service.update_profile_config(&target, config, warning, stats)?,
        )?),
        SettingsCommand::UpdateProfiles { profiles } => {
            Ok(serde_json::to_value(service.update_profiles(profiles)?)?)
        }
        SettingsCommand::CreateProfile { name } => {
            Ok(serde_json::to_value(service.create_profile(&name)?)?)
        }
        SettingsCommand::SelectProfile { id } => {
            Ok(serde_json::to_value(service.select_profile(&id)?)?)
        }
        SettingsCommand::DeleteProfile { id } => {
            Ok(serde_json::to_value(service.delete_profile(&id)?)?)
        }
        SettingsCommand::ExportSettings => {
            let json = service.export_settings()?;
            let directory = app_handle.path().download_dir()?;
            let path = directory.join(format!(
                "PSRC-settings-{}.json",
                chrono::Utc::now().format("%Y%m%d-%H%M%S-%f")
            ));
            let document: Value = serde_json::from_str(&json)?;
            crate::shell::storage::save_json(&path, &document)?;
            Ok(json!({ "json": json, "path": path.to_string_lossy() }))
        }
        SettingsCommand::ImportSettings { json } => {
            if !matches!(
                state.session.playback_snapshot().phase,
                crate::mods::session::player::PlaybackPhase::Idle
                    | crate::mods::session::player::PlaybackPhase::Failed
                    | crate::mods::session::player::PlaybackPhase::Ended
            ) {
                return Err(AppError::InvalidParams("请结束串流后导入配置".into()));
            }
            service.import_settings(&json)?;
            apply_windows(&app_handle, &service.get_snapshot())?;
            Ok(json!({ "general": service.get_snapshot(), "profiles": service.get_profiles() }))
        }
        SettingsCommand::GetSnapshot => {
            let mut settings = service.get_snapshot();
            let playback = state.session.playback_snapshot();
            settings.video_resolution = format!("{}p", playback.config.height);
            settings.video_fps = playback.config.fps;
            Ok(serde_json::to_value(settings)?)
        }
        SettingsCommand::Update { settings } => {
            let snapshot = service.update(settings)?;
            apply_windows(&app_handle, &snapshot)?;
            Ok(serde_json::to_value(snapshot)?)
        }
        SettingsCommand::GetAudioDevices => {
            #[cfg(target_os = "macos")]
            {
                return Ok(serde_json::to_value(
                    psrc_media::apple::audio_devices().map_err(AppError::Internal)?,
                )?);
            }
            #[cfg(target_os = "windows")]
            {
                return Ok(serde_json::to_value(
                    psrc_media::windows::audio_devices().map_err(AppError::Internal)?,
                )?);
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            {
                Ok(json!([]))
            }
        }
    }
}

fn apply_windows(app: &AppHandle, settings: &app_core::SettingsSnapshot) -> AppResult<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.set_fullscreen(settings.window_mode == "fullscreen")?;
    }
    let state = app.state::<crate::AppState>();
    let playback = state.session.playback_snapshot();
    let title = if settings.streamer_mode {
        "PlayStation · PSRC".into()
    } else {
        playback
            .host_id
            .as_deref()
            .and_then(|id| state.hosts.get_host_by_id(id).ok())
            .map(|host| format!("{} · PSRC", host.name))
            .unwrap_or_else(|| "PSRC".into())
    };
    for (label, window) in app.windows() {
        if label.starts_with("stream-") {
            window.set_title(&title)?;
        }
    }
    Ok(())
}
