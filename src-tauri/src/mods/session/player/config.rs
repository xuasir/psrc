use crate::error::{AppError, AppResult};
use psrc_media::stream::MediaMode;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionRoute {
    #[default]
    Direct,
    Psn,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Aspect {
    #[default]
    Fit,
    Fill,
    Stretch,
    Zoom,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Preset {
    Fast,
    #[default]
    Balanced,
    HighQuality,
    MetalFX,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PlayerConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub codec: String,
    pub mode: MediaMode,
    pub aspect: Aspect,
    pub preset: Preset,
    pub display_p3: bool,
    pub force_sdr: bool,
    pub sharpening: f64,
    pub audio_buffer_ms: u32,
    pub voice_processing: bool,
    pub start_mic_unmuted: bool,
    pub request_idr_on_fec_failure: bool,
    pub max_reported_loss: Option<f64>,
    pub volume: f64,
    pub audio_muted: bool,
    pub output_device_id: Option<String>,
    pub input_device_id: Option<String>,
}
impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20000,
            codec: "h264".into(),
            mode: MediaMode::AudioAndVideo,
            aspect: Aspect::Fit,
            preset: Preset::Balanced,
            display_p3: cfg!(target_os = "macos"),
            force_sdr: false,
            sharpening: 0.3,
            audio_buffer_ms: 24,
            voice_processing: cfg!(any(target_os = "macos", target_os = "windows")),
            start_mic_unmuted: false,
            request_idr_on_fec_failure: true,
            max_reported_loss: None,
            volume: 1.,
            audio_muted: false,
            output_device_id: None,
            input_device_id: None,
        }
    }
}
impl PlayerConfig {
    pub fn validate(&self) -> AppResult<()> {
        self.video()
            .validate()
            .map_err(|e| AppError::InvalidParams(e.to_string()))?;
        if !matches!(self.codec.as_str(), "h264" | "hevc" | "hevcHdr")
            || !self.sharpening.is_finite()
            || !(0.0..=1.0).contains(&self.sharpening)
            || !(5..=200).contains(&self.audio_buffer_ms)
            || !self.volume.is_finite()
            || !(0.0..=1.0).contains(&self.volume)
            || [&self.output_device_id, &self.input_device_id]
                .iter()
                .any(|id| {
                    id.as_ref()
                        .is_some_and(|id| id.len() >= 1024 || id.contains('\0'))
                })
        {
            return Err(AppError::InvalidParams(
                "视频编码、锐化或音频缓冲无效".into(),
            ));
        }
        self.network()
            .pipeline
            .validate()
            .map_err(|e| AppError::InvalidParams(e.to_string()))?;
        Ok(())
    }
    pub fn codec(&self) -> psengine_stream::Codec {
        match self.codec.as_str() {
            "hevc" => psengine_stream::Codec::Hevc,
            "hevcHdr" => psengine_stream::Codec::HevcHdr,
            _ => psengine_stream::Codec::H264,
        }
    }
    pub fn video(&self) -> psengine_takion::launch::VideoOptions {
        psengine_takion::launch::VideoOptions {
            width: self.width,
            height: self.height,
            fps: self.fps,
            bitrate_kbps: self.bitrate_kbps,
        }
    }
    pub fn control(
        &self,
        platform: app_core::HostPlatform,
    ) -> psengine_ctrl::ControlSessionOptions {
        psengine_ctrl::ControlSessionOptions {
            video_codec: match self.codec.as_str() {
                "hevc" => psengine_ctrl::ControlVideoCodec::Hevc,
                "hevcHdr" => psengine_ctrl::ControlVideoCodec::HevcHdr,
                _ => psengine_ctrl::ControlVideoCodec::H264,
            },
            keyboard: true,
            dualsense: platform == app_core::HostPlatform::Ps5,
            session_id_fallback: true,
        }
    }
    pub fn network(&self) -> psengine_takion::media::MediaNetworkConfig {
        let mut network = psengine_takion::media::MediaNetworkConfig::default();
        network.pipeline.audio.prefill = 1;
        network.pipeline.audio.wait = Duration::from_millis(12);
        network.pipeline.video.wait = psengine_stream::video::REALTIME_VIDEO_WAIT;
        network.pipeline.video.request_idr_on_fec_failure = self.request_idr_on_fec_failure;
        network.pipeline.max_reported_loss = self.max_reported_loss;
        network
    }
    pub fn allows_live_update(&self, next: &Self) -> bool {
        self.width == next.width
            && self.height == next.height
            && self.fps == next.fps
            && self.bitrate_kbps == next.bitrate_kbps
            && self.codec == next.codec
            && self.mode == next.mode
            && self.request_idr_on_fec_failure == next.request_idr_on_fec_failure
            && self.max_reported_loss == next.max_reported_loss
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PlayerAction {
    SubmitPin {
        pin: String,
    },
    SetKeyboardText {
        text: String,
    },
    CloseKeyboard {
        accept: bool,
    },
    SetMicrophoneMuted {
        muted: bool,
    },
    GoHome,
    RequestIdr,
    Pause,
    Resume,
    Retry,
    Fullscreen,
    Stop {
        #[serde(default)]
        put_to_sleep: bool,
    },
}
impl PlayerAction {
    pub fn name(&self) -> &'static str {
        match self {
            Self::SubmitPin { .. } => "submitPin",
            Self::SetKeyboardText { .. } => "setKeyboardText",
            Self::CloseKeyboard { .. } => "closeKeyboard",
            Self::SetMicrophoneMuted { .. } => "setMicrophoneMuted",
            Self::GoHome => "goHome",
            Self::RequestIdr => "requestIdr",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Retry => "retry",
            Self::Fullscreen => "fullscreen",
            Self::Stop { .. } => "stop",
        }
    }
}
