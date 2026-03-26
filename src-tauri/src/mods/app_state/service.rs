use crate::mods::app_state::AppStateProvider;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PingPayload {
    pub message: String,
    pub at: String,
}

pub struct AppStateService {
    app_handle: AppHandle,
}

impl AppStateService {
    pub fn new(app_handle: AppHandle) -> Self {
        Self { app_handle }
    }
}

#[async_trait]
impl AppStateProvider for AppStateService {
    fn get_version(&self) -> String {
        self.app_handle.package_info().version.to_string()
    }

    fn get_identity(&self) -> app_core::AppIdentity {
        app_core::AppIdentity::new(
            self.app_handle.package_info().name.clone(),
            self.app_handle.package_info().version.to_string(),
        )
    }

    fn ping(&self, message: &str) -> PingPayload {
        PingPayload {
            message: message.to_string(),
            at: chrono::Utc::now().to_rfc3339(),
        }
    }
}
