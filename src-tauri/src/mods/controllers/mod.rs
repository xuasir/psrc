use crate::error::{AppError, AppResult};
use app_input::{host::Host, Config};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tauri::{Emitter, Manager};
pub struct ControllerService {
    pub host: Arc<Host>,
    file: Option<PathBuf>,
}
impl ControllerService {
    pub fn new(app: &tauri::AppHandle) -> Arc<Self> {
        let file = app
            .path()
            .app_data_dir()
            .ok()
            .map(|p| p.join("controllers.json"));
        let config = file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Config>(&b).ok())
            .filter(|c| c.validate().is_ok())
            .unwrap_or_default();
        Arc::new(Self {
            host: Host::new(config),
            file,
        })
    }
    pub fn spawn(self: &Arc<Self>, app: tauri::AppHandle) -> app_core::BackgroundTask {
        let this = self.clone();
        app_core::BackgroundTask::spawn(move |cancel| {
            while !cancel.wait_cancelled(Duration::from_millis(100)) {
                let _ = app.emit("controllersUpdated", this.host.snapshot());
                let actions = this.host.navigation();
                if app
                    .get_webview_window("main")
                    .is_some_and(|w| w.is_focused().unwrap_or(false))
                {
                    for action in actions {
                        let _ = app.emit("controllerNavigation", action);
                    }
                }
            }
        })
    }
}
pub async fn handle_rpc(
    method: &str,
    params: Option<Value>,
    app: tauri::AppHandle,
) -> AppResult<Value> {
    let state = app.state::<crate::AppState>();
    let service = &state.controllers;
    let params = params.unwrap_or(Value::Null);
    match method {
        "getSnapshot" => {}
        "select" => {
            let id = params.get("id").and_then(Value::as_str).map(String::from);
            service.host.select(id).map_err(AppError::InvalidParams)?;
        }
        "configure" => {
            let config: Config = serde_json::from_value(params["config"].clone())
                .map_err(|e| AppError::InvalidParams(e.to_string()))?;
            config
                .validate()
                .map_err(|e| AppError::InvalidParams(e.into()))?;
            let file = service
                .file
                .as_ref()
                .ok_or_else(|| AppError::Internal("控制器配置路径不可用".into()))?;
            crate::shell::storage::save_json(file, &config)?;
            service
                .host
                .configure(config)
                .map_err(AppError::InvalidParams)?;
        }
        "capture" => {
            service.host.capture(
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| AppError::InvalidParams("capture.enabled".into()))?,
            );
        }
        "testRumble" => {
            service
                .host
                .test_rumble()
                .map_err(AppError::InvalidParams)?;
        }
        "testTriggers" => service
            .host
            .test_triggers()
            .map_err(AppError::InvalidParams)?,
        "testHaptics" => service
            .host
            .test_haptics()
            .map_err(AppError::InvalidParams)?,
        "testSpeaker" => service
            .host
            .test_speaker()
            .map_err(AppError::InvalidParams)?,
        "testMicrophone" => service
            .host
            .test_microphone()
            .map_err(AppError::InvalidParams)?,
        "testLights" => service
            .host
            .test_lights()
            .map_err(AppError::InvalidParams)?,
        "focusStream" => {
            state.session.focus_player()?;
            service.host.capture(false);
        }
        _ => return Err(AppError::InvalidParams(format!("controllers.{method}"))),
    }
    Ok(json!(service.host.snapshot()))
}
