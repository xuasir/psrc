use crate::mods::settings::SettingsProvider;
use async_trait::async_trait;

pub struct SettingsService;

impl SettingsService {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl SettingsProvider for SettingsService {
    fn get_snapshot(&self) -> app_core::SettingsSnapshot {
        app_core::SettingsSnapshot {
            theme: "system".to_string(),
            language: "zh-CN".to_string(),
            window_mode: "windowed".to_string(),
            video_resolution: "1080p".to_string(),
            video_fps: 60,
        }
    }
}
