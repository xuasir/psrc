use super::profiles::ProfilesSnapshot;
use crate::{
    error::{AppError, AppResult},
    mods::{session::player::PlayerConfig, settings::SettingsProvider},
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex};
use tauri::Manager;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDocument {
    pub general: app_core::SettingsSnapshot,
    pub profiles: ProfilesSnapshot,
}
pub struct SettingsService {
    state: Mutex<SettingsDocument>,
    path: Option<PathBuf>,
}
impl SettingsService {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(initial(&PlayerConfig::default())),
            path: None,
        }
    }
    pub fn for_app(app: &tauri::AppHandle) -> Self {
        let path = app
            .path()
            .app_data_dir()
            .ok()
            .map(|path| path.join("desktop-settings.json"));
        let legacy = path
            .as_ref()
            .and_then(|path| std::fs::read(path.with_file_name("streaming-settings.json")).ok())
            .and_then(|bytes| serde_json::from_slice::<PlayerConfig>(&bytes).ok())
            .filter(|config| config.validate().is_ok())
            .unwrap_or_default();
        let document = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| {
                serde_json::from_slice::<SettingsDocument>(&bytes)
                    .ok()
                    .filter(|document| validate(document).is_ok())
                    .or_else(|| {
                        serde_json::from_slice::<app_core::SettingsSnapshot>(&bytes)
                            .ok()
                            .and_then(|general| {
                                let document = SettingsDocument {
                                    general,
                                    profiles: ProfilesSnapshot::initial(&legacy),
                                };
                                validate(&document).ok().map(|_| document)
                            })
                    })
            })
            .unwrap_or_else(|| initial(&legacy));
        Self {
            state: Mutex::new(document),
            path,
        }
    }
    fn commit(
        &self,
        change: impl FnOnce(&mut SettingsDocument) -> AppResult<()>,
    ) -> AppResult<SettingsDocument> {
        let mut current = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let mut next = current.clone();
        change(&mut next)?;
        validate(&next)?;
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| AppError::Internal("设置存储路径不可用".into()))?;
        // 通用设置和全部档案在一个原子提交点保存，导入失败保留旧文档。
        crate::shell::storage::save_json(path, &next)?;
        *current = next.clone();
        Ok(next)
    }
}
fn initial(legacy: &PlayerConfig) -> SettingsDocument {
    SettingsDocument {
        general: app_core::SettingsSnapshot {
            theme: "system".into(),
            language: "zh-CN".into(),
            window_mode: "windowed".into(),
            video_resolution: "1080p".into(),
            video_fps: 60,
            startup_page: "hosts".into(),
            streamer_mode: false,
            keep_screen_awake: true,
            disconnect_action: "askEveryTime".into(),
            suspend_action: "pauseOnly".into(),
        },
        profiles: ProfilesSnapshot::initial(legacy),
    }
}
fn validate(document: &SettingsDocument) -> AppResult<()> {
    let settings = &document.general;
    if !matches!(settings.theme.as_str(), "system" | "dark" | "light")
        || !matches!(settings.language.as_str(), "zh-CN" | "en-US")
        || !matches!(settings.window_mode.as_str(), "windowed" | "fullscreen")
        || !matches!(
            settings.startup_page.as_str(),
            "hosts" | "remote" | "controller" | "settings"
        )
    {
        return Err(AppError::InvalidParams("界面设置值无效".into()));
    }
    if !matches!(
        settings.disconnect_action.as_str(),
        "none" | "sleepConsole" | "askEveryTime"
    ) || !matches!(
        settings.suspend_action.as_str(),
        "pauseOnly" | "disconnect" | "disconnectAndSleep"
    ) {
        return Err(AppError::InvalidParams("会话结束或后台策略无效".into()));
    }
    document.profiles.validate()
}
impl SettingsProvider for SettingsService {
    fn get_snapshot(&self) -> app_core::SettingsSnapshot {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .general
            .clone()
    }
    fn update(
        &self,
        settings: app_core::SettingsSnapshot,
    ) -> AppResult<app_core::SettingsSnapshot> {
        Ok(self
            .commit(|document| {
                document.general = settings;
                Ok(())
            })?
            .general)
    }
    fn get_profiles(&self) -> ProfilesSnapshot {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .profiles
            .clone()
    }
    fn update_profiles(&self, profiles: ProfilesSnapshot) -> AppResult<ProfilesSnapshot> {
        Ok(self
            .commit(|document| {
                document.profiles = profiles;
                Ok(())
            })?
            .profiles)
    }
    fn update_profile_config(
        &self,
        target: &str,
        config: PlayerConfig,
        warning: u32,
        stats: bool,
    ) -> AppResult<ProfilesSnapshot> {
        config.validate()?;
        Ok(self
            .commit(|document| {
                let id = document.profiles.active_profile_id.clone();
                let profile = document
                    .profiles
                    .profiles
                    .iter_mut()
                    .find(|profile| profile.id == id)
                    .unwrap();
                let video = super::profiles::VideoProfile::from_player(&config);
                match target {
                    "ps5" => profile.ps5 = video,
                    "ps4" => profile.ps4 = video,
                    "local" => profile.local = video,
                    _ => return Err(AppError::InvalidParams("视频目标无效".into())),
                }
                profile.audio_network = super::profiles::AudioNetworkProfile::from_player(&config);
                profile.audio_network.packet_loss_warning_percent = warning;
                profile.audio_network.show_stats_overlay = stats;
                Ok(())
            })?
            .profiles)
    }
    fn create_profile(&self, name: &str) -> AppResult<ProfilesSnapshot> {
        Ok(self
            .commit(|document| document.profiles.create(name))?
            .profiles)
    }
    fn select_profile(&self, id: &str) -> AppResult<ProfilesSnapshot> {
        Ok(self
            .commit(|document| document.profiles.select(id))?
            .profiles)
    }
    fn delete_profile(&self, id: &str) -> AppResult<ProfilesSnapshot> {
        Ok(self
            .commit(|document| document.profiles.delete(id))?
            .profiles)
    }
    fn export_settings(&self) -> AppResult<String> {
        serde_json::to_string_pretty(&*self.state.lock().unwrap_or_else(|error| error.into_inner()))
            .map_err(AppError::from)
    }
    fn import_settings(&self, json: &str) -> AppResult<()> {
        if json.len() > 262_144 {
            return Err(AppError::InvalidParams("配置 JSON 超过 256 KiB".into()));
        }
        let imported: SettingsDocument = serde_json::from_str(json)
            .map_err(|_| AppError::InvalidParams("配置 JSON 格式无效".into()))?;
        self.commit(|document| {
            *document = imported;
            Ok(())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct TestDirectory(PathBuf);
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn profiles_persist_target_settings_and_reject_invalid_import_atomically() {
        let directory = TestDirectory(std::env::temp_dir().join(format!(
            "psrc-profile-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        )));
        std::fs::create_dir_all(&directory.0).unwrap();
        let path = directory.0.join("settings.json");
        let service = SettingsService {
            state: Mutex::new(initial(&PlayerConfig::default())),
            path: Some(path.clone()),
        };
        let created = service.create_profile("低延迟").unwrap();
        let id = created.active_profile_id;
        let mut video = service
            .get_profiles()
            .active()
            .player_config("ps5")
            .unwrap();
        video.width = 1280;
        video.height = 720;
        video.bitrate_kbps = 10000;
        service
            .update_profile_config("ps5", video, 40, true)
            .unwrap();
        let profiles = service.get_profiles();
        assert_eq!(profiles.active().player_config("ps5").unwrap().height, 720);
        assert_eq!(
            profiles.active().player_config("local").unwrap().height,
            1080
        );
        assert_eq!(
            profiles.active().player_config("ps4").unwrap().codec,
            "h264"
        );
        let exported = service.export_settings().unwrap();
        let mut invalid: serde_json::Value = serde_json::from_str(&exported).unwrap();
        invalid["profiles"]["activeProfileId"] = "missing".into();
        let before = std::fs::read(&path).unwrap();
        assert!(service.import_settings(&invalid.to_string()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(service.export_settings().unwrap(), exported);
        let restored = SettingsService {
            state: Mutex::new(serde_json::from_slice(&before).unwrap()),
            path: Some(path),
        };
        assert_eq!(restored.get_profiles().active_profile_id, id);
        assert_eq!(
            restored
                .get_profiles()
                .active()
                .audio_network
                .packet_loss_warning_percent,
            40
        );
        restored.import_settings(&exported).unwrap();
        restored.delete_profile(&id).unwrap();
        assert_eq!(restored.get_profiles().profiles.len(), 1);
        assert!(restored.delete_profile("profile-default").is_err());
    }
}
