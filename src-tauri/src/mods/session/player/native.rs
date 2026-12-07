use super::config::{Aspect, PlayerConfig, Preset};
use crate::error::{AppError, AppResult};
use psrc_media::{
    diagnostics::{Event, Statistics},
    packets::Packet,
};
use std::sync::Arc;

pub enum NativeMedia {
    #[cfg(target_os = "macos")]
    Apple(psrc_media::apple::AppleMedia),
    #[cfg(target_os = "windows")]
    Windows(psrc_media::windows::WindowsMedia),
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Unsupported,
}
impl NativeMedia {
    /// 由 Tauri 主线程调用，原生窗口生命周期继续归属 Tauri。
    pub fn create(window: &tauri::Window, config: &PlayerConfig) -> AppResult<Arc<Self>> {
        #[cfg(target_os = "macos")]
        {
            let media = unsafe {
                psrc_media::apple::AppleMedia::create(window.ns_window()?, Self::settings(config))
            }
            .map_err(AppError::Internal)?;
            media
                .configure_audio(
                    config.volume,
                    config.audio_muted,
                    config.output_device_id.as_deref(),
                    config.input_device_id.as_deref(),
                )
                .map_err(AppError::Internal)?;
            return Ok(Arc::new(Self::Apple(media)));
        }
        #[cfg(target_os = "windows")]
        {
            let media = unsafe {
                psrc_media::windows::WindowsMedia::create(
                    window.hwnd()?.0.cast(),
                    Self::windows_settings(config),
                )
            }
            .map_err(AppError::Internal)?;
            return Ok(Arc::new(Self::Windows(media)));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (window, config);
            Err(AppError::Internal("当前平台的原生媒体后端待接入".into()))
        }
    }
    #[cfg(target_os = "macos")]
    fn settings(config: &PlayerConfig) -> psrc_media::apple::Settings {
        use psrc_media::stream::MediaMode;
        psrc_media::apple::Settings {
            aspect: match config.aspect {
                Aspect::Fit => 0,
                Aspect::Fill => 1,
                Aspect::Stretch => 2,
                Aspect::Zoom => 3,
            },
            preset: match config.preset {
                Preset::Fast => 0,
                Preset::Balanced => 1,
                Preset::HighQuality => 2,
                Preset::MetalFX => 3,
            },
            display_p3: config.display_p3.into(),
            tone_mapping: config.force_sdr.into(),
            sharpening: config.sharpening,
            audio_buffer_ms: config.audio_buffer_ms,
            // USB / 蓝牙沿 Rust 软件 DSP 统一处理。
            voice_processing: 0,
            av_mode: match config.mode {
                MediaMode::AudioAndVideo => 0,
                MediaMode::VideoOnly => 1,
                MediaMode::AudioOnly => 2,
            },
        }
    }
    #[cfg(target_os = "windows")]
    fn windows_settings(config: &PlayerConfig) -> psrc_media::windows::Settings {
        use psrc_media::stream::MediaMode;
        psrc_media::windows::Settings {
            aspect: match config.aspect {
                Aspect::Fit => 0,
                Aspect::Fill => 1,
                Aspect::Stretch => 2,
                Aspect::Zoom => 3,
            },
            preset: match config.preset {
                Preset::Fast => 0,
                Preset::Balanced => 1,
                Preset::HighQuality | Preset::MetalFX => 2,
            },
            sharpening: config.sharpening,
            av_mode: match config.mode {
                MediaMode::AudioAndVideo => 0,
                MediaMode::VideoOnly => 1,
                MediaMode::AudioOnly => 2,
            },
            audio_buffer_ms: config.audio_buffer_ms,
            volume: config.volume,
            audio_muted: config.audio_muted,
            output_device_id: config.output_device_id.clone(),
            input_device_id: config.input_device_id.clone(),
            voice_processing: false,
            force_sdr: config.force_sdr,
        }
    }
    pub fn consume(&self, packet: Packet) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.consume(packet),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.consume(packet),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => drop(packet),
        }
    }
    pub fn pause(&self, paused: bool) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.pause(paused),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.pause(paused),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {
                let _ = paused;
            }
        }
    }
    pub fn microphone(&self, muted: bool) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.set_microphone_muted(muted),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.set_microphone_muted(muted),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {
                let _ = muted;
            }
        }
    }
    pub fn prohibit_display(&self, prohibited: bool) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.set_display_prohibited(prohibited),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.set_display_prohibited(prohibited),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {
                let _ = prohibited;
            }
        }
    }
    pub fn statistics(&self) -> Statistics {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.statistics(),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.statistics(),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => Statistics::default(),
        }
    }
    pub fn events(&self) -> Vec<Event> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.take_events(),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.take_events(),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => Vec::new(),
        }
    }
    pub fn microphone_pcm(&self) -> Vec<[f32; 480]> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media.take_microphone(),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.take_microphone(),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => Vec::new(),
        }
    }
    pub fn audio_devices() -> Result<Vec<(String, String, bool, bool)>, String> {
        #[cfg(target_os = "macos")]
        {
            return psrc_media::apple::audio_devices().map(|devices| {
                devices
                    .into_iter()
                    .map(|d| (d.id, d.name, d.input, d.output))
                    .collect()
            });
        }
        #[cfg(target_os = "windows")]
        {
            return psrc_media::windows::audio_devices().map(|devices| {
                devices
                    .into_iter()
                    .map(|d| (d.id, d.name, d.input, d.output))
                    .collect()
            });
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Ok(Vec::new())
    }
    /// 仅更新音频，窗口与视频配置仍由 Tauri 主线程持有。
    pub fn configure_audio(&self, config: &PlayerConfig) -> AppResult<()> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => media
                .configure_audio(
                    config.volume,
                    config.audio_muted,
                    config.output_device_id.as_deref(),
                    config.input_device_id.as_deref(),
                )
                .map_err(AppError::Internal),
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media
                .configure(Self::windows_settings(config))
                .map_err(AppError::Internal),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {
                let _ = config;
                Ok(())
            }
        }
    }
    /// 由 Tauri 主线程调用，当前会话参数已由上层验证。
    pub fn configure(&self, config: &PlayerConfig) -> AppResult<()> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => {
                unsafe { media.configure(Self::settings(config)) }.map_err(AppError::Internal)?;
                media
                    .configure_audio(
                        config.volume,
                        config.audio_muted,
                        config.output_device_id.as_deref(),
                        config.input_device_id.as_deref(),
                    )
                    .map_err(AppError::Internal)
            }
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media
                .configure(Self::windows_settings(config))
                .map_err(AppError::Internal),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {
                let _ = config;
                Err(AppError::Internal("原生媒体后端不可用".into()))
            }
        }
    }
    /// 由 Tauri 主线程调用，移除视图后媒体执行域释放资源。
    pub fn detach(&self) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Apple(media) => unsafe { media.detach() },
            #[cfg(target_os = "windows")]
            Self::Windows(media) => media.detach(),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unsupported => {}
        }
    }
}
