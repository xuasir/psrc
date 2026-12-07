use crate::{
    error::{AppError, AppResult},
    mods::session::player::PlayerConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VideoProfile {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub codec: String,
    pub aspect: super::super::session::player::config::Aspect,
    pub preset: super::super::session::player::config::Preset,
    pub display_p3: bool,
    pub force_sdr: bool,
    pub sharpening: f64,
}
impl VideoProfile {
    pub fn from_player(config: &PlayerConfig) -> Self {
        Self {
            width: config.width,
            height: config.height,
            fps: config.fps,
            bitrate_kbps: config.bitrate_kbps,
            codec: config.codec.clone(),
            aspect: config.aspect,
            preset: config.preset,
            display_p3: config.display_p3,
            force_sdr: config.force_sdr,
            sharpening: config.sharpening,
        }
    }
    fn apply(&self, config: &mut PlayerConfig) {
        config.width = self.width;
        config.height = self.height;
        config.fps = self.fps;
        config.bitrate_kbps = self.bitrate_kbps;
        config.codec = self.codec.clone();
        config.aspect = self.aspect;
        config.preset = self.preset;
        config.display_p3 = self.display_p3;
        config.force_sdr = self.force_sdr;
        config.sharpening = self.sharpening;
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioNetworkProfile {
    pub mode: psrc_media::stream::MediaMode,
    pub audio_buffer_ms: u32,
    pub voice_processing: bool,
    pub start_mic_unmuted: bool,
    pub request_idr_on_fec_failure: bool,
    pub max_reported_loss: Option<f64>,
    pub packet_loss_warning_percent: u32,
    pub show_stats_overlay: bool,
    pub volume: f64,
    pub audio_muted: bool,
    pub output_device_id: Option<String>,
    pub input_device_id: Option<String>,
}
impl AudioNetworkProfile {
    pub fn from_player(config: &PlayerConfig) -> Self {
        Self {
            mode: config.mode,
            audio_buffer_ms: config.audio_buffer_ms,
            voice_processing: config.voice_processing,
            start_mic_unmuted: config.start_mic_unmuted,
            request_idr_on_fec_failure: config.request_idr_on_fec_failure,
            max_reported_loss: config.max_reported_loss,
            packet_loss_warning_percent: 35,
            show_stats_overlay: false,
            volume: config.volume,
            audio_muted: config.audio_muted,
            output_device_id: config.output_device_id.clone(),
            input_device_id: config.input_device_id.clone(),
        }
    }
    fn apply(&self, config: &mut PlayerConfig) {
        config.mode = self.mode;
        config.audio_buffer_ms = self.audio_buffer_ms;
        config.voice_processing = self.voice_processing;
        config.start_mic_unmuted = self.start_mic_unmuted;
        config.request_idr_on_fec_failure = self.request_idr_on_fec_failure;
        config.max_reported_loss = self.max_reported_loss;
        config.volume = self.volume;
        config.audio_muted = self.audio_muted;
        config.output_device_id = self.output_device_id.clone();
        config.input_device_id = self.input_device_id.clone();
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserProfile {
    pub id: String,
    pub name: String,
    pub ps5: VideoProfile,
    pub ps4: VideoProfile,
    pub local: VideoProfile,
    pub audio_network: AudioNetworkProfile,
}
impl UserProfile {
    pub fn player_config(&self, target: &str) -> AppResult<PlayerConfig> {
        let video = match target {
            "ps5" => &self.ps5,
            "ps4" => &self.ps4,
            "local" => &self.local,
            _ => return Err(AppError::InvalidParams("视频目标无效".into())),
        };
        let mut config = PlayerConfig::default();
        video.apply(&mut config);
        self.audio_network.apply(&mut config);
        // PS4 在任何路由中均使用 H.264，避免本地高画质分档改变主机能力约束。
        if target == "ps4" {
            config.codec = "h264".into();
        }
        config.validate()?;
        Ok(config)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfilesSnapshot {
    pub version: u32,
    pub active_profile_id: String,
    pub profiles: Vec<UserProfile>,
}
impl ProfilesSnapshot {
    pub fn initial(legacy: &PlayerConfig) -> Self {
        let mut ps4 = legacy.clone();
        ps4.codec = "h264".into();
        ps4.bitrate_kbps = 15_000;
        Self {
            version: 1,
            active_profile_id: "profile-default".into(),
            profiles: vec![UserProfile {
                id: "profile-default".into(),
                name: "默认配置".into(),
                ps5: VideoProfile::from_player(legacy),
                ps4: VideoProfile::from_player(&ps4),
                local: VideoProfile::from_player(legacy),
                audio_network: AudioNetworkProfile::from_player(legacy),
            }],
        }
    }
    pub fn active(&self) -> &UserProfile {
        self.profiles
            .iter()
            .find(|profile| profile.id == self.active_profile_id)
            .unwrap()
    }
    pub fn validate(&self) -> AppResult<()> {
        if self.version != 1
            || self.profiles.is_empty()
            || self.profiles.len() > 32
            || !self
                .profiles
                .iter()
                .any(|profile| profile.id == self.active_profile_id)
        {
            return Err(AppError::InvalidParams(
                "配置档案版本、数量或当前档案无效".into(),
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for profile in &self.profiles {
            if profile.id.is_empty()
                || profile.id.len() > 100
                || !ids.insert(&profile.id)
                || profile.name.trim().is_empty()
                || profile.name.len() > 200
                || profile.ps4.codec != "h264"
                || !(10..=80).contains(&profile.audio_network.packet_loss_warning_percent)
            {
                return Err(AppError::InvalidParams(
                    "档案名称、ID、PS4 编码或丢包阈值无效".into(),
                ));
            }
            for target in ["ps5", "ps4", "local"] {
                profile.player_config(target)?;
            }
        }
        Ok(())
    }
    pub fn create(&mut self, name: &str) -> AppResult<()> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let mut profile = self.active().clone();
        profile.id = format!(
            "profile-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        profile.name = name.trim().to_owned();
        self.active_profile_id = profile.id.clone();
        self.profiles.push(profile);
        self.validate()
    }
    pub fn select(&mut self, id: &str) -> AppResult<()> {
        if !self.profiles.iter().any(|profile| profile.id == id) {
            return Err(AppError::NotFound("配置档案".into()));
        }
        self.active_profile_id = id.to_owned();
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> AppResult<()> {
        if self.profiles.len() == 1 {
            return Err(AppError::InvalidParams("请保留至少一个配置档案".into()));
        }
        if !self.profiles.iter().any(|profile| profile.id == id) {
            return Err(AppError::NotFound("配置档案".into()));
        }
        self.profiles.retain(|profile| profile.id != id);
        if self.active_profile_id == id {
            self.active_profile_id = self.profiles[0].id.clone();
        }
        Ok(())
    }
}
