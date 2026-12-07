use super::*;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
enum Command {
    GetSnapshot,
    BeginLogin,
    CancelLogin,
    RefreshDevices,
    Logout,
}
pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app: tauri::AppHandle,
) -> AppResult<Value> {
    let state = app.state::<crate::AppState>();
    let account = state.account.clone();
    if state.session.remote_pairing_active() && method != "getSnapshot" {
        return Err(AppError::InvalidParams(
            "请等待自动配对结束或取消配对".into(),
        ));
    }
    let command: Command = serde_json::from_value(match params {
        Some(params) => json!({"method": method, "params": params}),
        None => json!({"method": method}),
    })
    .map_err(|_| AppError::InvalidParams("PSN 账号操作参数无效".into()))?;
    let snapshot = match command {
        Command::GetSnapshot => account.snapshot(),
        Command::BeginLogin => {
            if !matches!(
                state.session.playback_snapshot().phase,
                crate::mods::session::player::PlaybackPhase::Idle
                    | crate::mods::session::player::PlaybackPhase::Ended
                    | crate::mods::session::player::PlaybackPhase::Failed
            ) {
                return Err(AppError::InvalidParams(
                    "结束当前串流后可以切换 PSN 登录".into(),
                ));
            }
            state.session.clear_psn_after_cleanup().await?;
            account.begin_login().await?
        }
        Command::CancelLogin => {
            let snapshot = account.cancel_login();
            if let Some(window) = app.get_webview_window("psn-login") {
                window.close()?;
            }
            snapshot
        }
        Command::RefreshDevices => account.devices().await?,
        Command::Logout => {
            if !matches!(
                state.session.get_snapshot().phase,
                app_core::SessionPhase::Idle | app_core::SessionPhase::Error
            ) {
                return Err(AppError::InvalidParams("结束当前会话后可以退出 PSN".into()));
            }
            state.session.clear_psn_after_cleanup().await?;
            let snapshot = account.logout()?;
            if let Some(window) = app.get_webview_window("main") {
                window.clear_all_browsing_data()?;
            }
            if let Some(window) = app.get_webview_window("psn-login") {
                window.close()?;
            }
            snapshot
        }
    };
    Ok(serde_json::to_value(snapshot)?)
}
