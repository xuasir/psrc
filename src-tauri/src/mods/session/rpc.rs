use crate::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionCommand {
    PairRemote {
        host_id: String,
        device_id: String,
    },
    CancelRemotePairing,
    GetRemotePairing,
    GetSnapshot,
    GetPlayback,
    StartStreaming {
        host_id: String,
        config: Option<super::player::PlayerConfig>,
        #[serde(default)]
        route: super::player::ConnectionRoute,
        device_id: Option<String>,
    },
    ConfigurePlayer {
        generation: u64,
        config: super::player::PlayerConfig,
    },
    PlayerAction {
        generation: u64,
        request: super::player::PlayerAction,
    },
    SelectHost {
        host_id: Option<String>,
    },
    StartRegistration {
        host_id: String,
        #[serde(default)]
        input: psengine_registry::HostPreparationInput,
    },
    PrepareRegistration {
        host_id: String,
        #[serde(default)]
        input: psengine_registry::HostPreparationInput,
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
    ConnectRemote {
        host_id: String,
        device_id: Option<String>,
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

    if service.remote_pairing_active()
        && !matches!(
            command,
            SessionCommand::GetSnapshot
                | SessionCommand::GetPlayback
                | SessionCommand::GetRemotePairing
                | SessionCommand::CancelRemotePairing
        )
    {
        return Err(AppError::InvalidParams(
            "请等待自动配对结束或取消配对".into(),
        ));
    }
    match command {
        SessionCommand::GetRemotePairing => {
            Ok(serde_json::to_value(service.remote_pairing_snapshot())?)
        }
        SessionCommand::PairRemote { host_id, device_id } => {
            let account = state.account.snapshot();
            if !account.signed_in
                || !account.devices.iter().any(|device| {
                    device.host_id == host_id
                        && device.device_id == device_id
                        && device.remote_play_enabled
                })
            {
                return Err(AppError::InvalidParams(
                    "请查询已开启远程游玩的 PSN 主机".into(),
                ));
            }
            service
                .pair_remote(host_id, device_id, state.account.client()?)
                .await?;
            Ok(json!({ "paired": true }))
        }
        SessionCommand::CancelRemotePairing => {
            service.cancel_remote_pairing();
            Ok(json!({}))
        }
        SessionCommand::GetSnapshot => Ok(serde_json::to_value(service.get_snapshot())?),
        SessionCommand::GetPlayback => Ok(serde_json::to_value(service.playback_snapshot())?),
        SessionCommand::StartStreaming {
            host_id,
            config,
            route,
            device_id,
        } => {
            let config = match config {
                Some(config) => config,
                None => {
                    let host = state.hosts.get_host_by_id(&host_id)?;
                    let target = if host.platform == app_core::HostPlatform::Ps4 {
                        "ps4"
                    } else if route == super::player::ConnectionRoute::Direct {
                        "local"
                    } else {
                        "ps5"
                    };
                    state
                        .settings
                        .get_profiles()
                        .active()
                        .player_config(target)?
                }
            };
            Ok(serde_json::to_value(
                service
                    .start_streaming(host_id, Some(config), route, device_id)
                    .await?,
            )?)
        }
        SessionCommand::ConfigurePlayer { generation, config } => Ok(serde_json::to_value(
            service.configure_player(generation, config).await?,
        )?),
        SessionCommand::PlayerAction {
            generation,
            request,
        } => Ok(serde_json::to_value(
            service.player_action(generation, request).await?,
        )?),
        SessionCommand::SelectHost { host_id } => {
            Ok(serde_json::to_value(service.select_host(host_id)?)?)
        }
        SessionCommand::StartRegistration { host_id, input } => Ok(serde_json::to_value(
            service.start_registration(host_id, input)?,
        )?),
        SessionCommand::PrepareRegistration { host_id, input } => Ok(serde_json::to_value(
            service.prepare_registration(host_id, input)?,
        )?),
        SessionCommand::SubmitRegistrationPin { pin } => {
            Ok(serde_json::to_value(service.submit_registration_pin(pin)?)?)
        }
        SessionCommand::SubmitRegistrationCredentials { payload } => Ok(serde_json::to_value(
            service.submit_registration_credentials(payload)?,
        )?),
        SessionCommand::FinalizeRegistration => {
            let result =
                tauri::async_runtime::spawn_blocking(move || service.finalize_registration())
                    .await
                    .map_err(|e| AppError::Internal(format!("注册后台任务失败：{e}")))??;
            Ok(serde_json::to_value(result)?)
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
        SessionCommand::ResumeSession => {
            let playback = service.playback_snapshot();
            if playback.host_id.is_some()
                && !matches!(
                    playback.phase,
                    super::player::PlaybackPhase::Idle | super::player::PlaybackPhase::Ended
                )
            {
                service
                    .player_action(
                        playback.generation,
                        if playback.phase == super::player::PlaybackPhase::Failed {
                            super::player::PlayerAction::Retry
                        } else {
                            super::player::PlayerAction::Resume
                        },
                    )
                    .await?;
                action_result(service.get_snapshot())
            } else {
                Ok(serde_json::to_value(service.resume_session()?)?)
            }
        }
        SessionCommand::CancelRegistration => {
            Ok(serde_json::to_value(service.cancel_registration()?)?)
        }
        SessionCommand::Connect { host_id } => {
            service
                .start_streaming(host_id, None, super::player::ConnectionRoute::Direct, None)
                .await?;
            action_result(service.get_snapshot())
        }
        SessionCommand::ConnectRemote { host_id, device_id } => {
            service
                .start_streaming(
                    host_id,
                    None,
                    super::player::ConnectionRoute::Psn,
                    device_id,
                )
                .await?;
            action_result(service.get_snapshot())
        }
        SessionCommand::Disconnect => {
            let playback = service.playback_snapshot();
            if matches!(
                playback.phase,
                super::player::PlaybackPhase::Idle
                    | super::player::PlaybackPhase::Ended
                    | super::player::PlaybackPhase::Failed
            ) {
                Ok(serde_json::to_value(service.disconnect()?)?)
            } else {
                service
                    .player_action(
                        playback.generation,
                        super::player::PlayerAction::Stop {
                            put_to_sleep: false,
                        },
                    )
                    .await?;
                action_result(service.get_snapshot())
            }
        }
    }
}

fn action_result(snapshot: app_core::SessionSnapshot) -> AppResult<Value> {
    Ok(serde_json::to_value(app_core::SessionActionResult {
        accepted: true,
        snapshot,
        registration_record: None,
        launch_request: None,
    })?)
}
