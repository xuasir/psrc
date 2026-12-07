//! 移动宿主配置到共享领域模型的窄转换。
use app_core::{HostDetail, HostRegistrationRecord, RemotePlayProtocolProfile as Profile};
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionConfig {
    pub host_id: String,
    pub host_name: String,
    pub address: String,
    pub profile: Profile,
    pub session_port: u16,
    pub credential: HostRegistrationRecord,
    pub video: VideoConfig,
    pub audio: super::audio::Settings,
    #[serde(default = "default_av_mode")]
    pub av_mode: String,
    #[serde(default)]
    pub network: NetworkConfig,
    pub remote: Option<RemoteConfig>,
}
fn default_av_mode() -> String {
    "audioAndVideo".into()
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub codec: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct NetworkConfig {
    pub audio_prefill: usize,
    pub audio_wait_ms: u64,
    pub video_wait_ms: u64,
    pub max_reported_loss: Option<f64>,
    pub request_idr_on_fec_failure: bool,
}
impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            audio_prefill: 3,
            audio_wait_ms: 12,
            video_wait_ms: psengine_stream::video::REALTIME_VIDEO_WAIT.as_millis() as u64,
            max_reported_loss: None,
            request_idr_on_fec_failure: true,
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteConfig {
    pub account_id: String,
    pub access_token: String,
    pub device: Option<String>,
    pub storage_directory: String,
}
impl SessionConfig {
    pub fn validate(&self) -> Result<(), String> {
        self.audio.validate()?;
        if self.host_id.is_empty()
            || self.host_id.len() > 256
            || self.host_id.chars().any(char::is_control)
            || self.host_name.len() > 256
            || self.session_port == 0
            || self.credential.rp_key.len() != 32
            || !self
                .credential
                .rp_key
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
            || self.credential.rp_regist_key.is_empty()
            || self.credential.rp_regist_key.len() > 128
            || self.credential.server_mac.is_empty()
            || !matches!(self.video.codec.as_str(), "h264" | "hevc" | "hevcHdr")
            || !matches!(
                self.av_mode.as_str(),
                "audioAndVideo" | "audioOnly" | "videoOnly"
            )
        {
            return Err("invalid_session".into());
        }
        if self.remote.is_none() {
            app_core::HostAddress::parse(&self.address).map_err(|_| "invalid_address")?;
        } else if let Some(remote) = &self.remote {
            // 主 PS4 由账号唤醒；PS5 使用已识别的设备目标。
            if !matches!(
                (self.profile, remote.device.is_some()),
                (Profile::Ps4V10, false) | (Profile::Ps5V1, true)
            ) {
                return Err("invalid_remote_target".into());
            }
        }
        self.video_options().validate().map_err(|e| e.to_string())?;
        self.control_options()
            .validate(self.profile)
            .map_err(|e| e.to_string())?;
        self.network_config()
            .pipeline
            .validate()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn video_options(&self) -> psengine_takion::launch::VideoOptions {
        psengine_takion::launch::VideoOptions {
            width: self.video.width,
            height: self.video.height,
            fps: self.video.fps,
            bitrate_kbps: self.video.bitrate_kbps,
        }
    }
    pub fn control_options(&self) -> psengine_ctrl::ControlSessionOptions {
        psengine_ctrl::ControlSessionOptions {
            video_codec: match self.video.codec.as_str() {
                "h264" => psengine_ctrl::ControlVideoCodec::H264,
                "hevc" => psengine_ctrl::ControlVideoCodec::Hevc,
                "hevcHdr" => psengine_ctrl::ControlVideoCodec::HevcHdr,
                _ => psengine_ctrl::ControlVideoCodec::H264,
            },
            keyboard: true,
            // PS5 按 DualSense 能力协商，主机据此开启扳机与触觉反馈。
            dualsense: self.profile == Profile::Ps5V1,
            session_id_fallback: true,
        }
    }
    pub fn network_config(&self) -> psengine_takion::media::MediaNetworkConfig {
        let mut config = psengine_takion::media::MediaNetworkConfig::default();
        config.pipeline.audio.prefill = self.network.audio_prefill;
        config.pipeline.audio.wait = Duration::from_millis(self.network.audio_wait_ms);
        config.pipeline.video.wait = Duration::from_millis(self.network.video_wait_ms);
        config.pipeline.max_reported_loss = self.network.max_reported_loss;
        config.pipeline.video.request_idr_on_fec_failure = self.network.request_idr_on_fec_failure;
        config
    }
    pub fn host(&self) -> HostDetail {
        let mut record = self.credential.clone();
        record.credential_ref = None;
        record.target = Some(app_core::HostRegistrationTarget {
            profile: self.profile,
            registration_port: self.session_port,
            session_port: self.session_port,
            psn_account_id: record
                .target
                .as_ref()
                .and_then(|target| target.psn_account_id.clone()),
        });
        HostDetail {
            id: self.host_id.clone(),
            name: self.host_name.clone(),
            address: Some(if self.address.is_empty() {
                "127.0.0.1".into()
            } else {
                self.address.clone()
            }),
            kind: app_core::HostKind::Registered,
            platform: self.profile.platform(),
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![app_core::HostCapability::Streaming],
            labels: Vec::new(),
            registered_at: Some(record.completed_at.clone()),
            registration_record: Some(record),
            discovery: None,
            last_connected_at: None,
            last_seen_at: None,
            note: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remote_target_obeys_console_selection_semantics() {
        let input = json!({
            "hostId":"paired-console", "hostName":"Console", "address":"", "profile":"ps4V10", "sessionPort":9295,
            "credential":{"rpRegistKey":"0123456789abcdef", "rpKey":"11".repeat(16), "rpKeyType":0,
                "serverMac":"001122334455", "completedAt":"2026-12-05T00:00:00Z"},
            "audio":{"voiceProcessing":true,"microphoneGain":1.0,"audioBufferMs":24},
            "video":{"width":1280,"height":720,"fps":60,"bitrateKbps":10000,"codec":"h264"},
            "remote":{"accountId":"AQAAAAAAAAA=","accessToken":"fixture","device":null,"storageDirectory":"/tmp/psrc-remote"}
        });
        let mut config: SessionConfig = serde_json::from_value(input).unwrap();
        config.validate().unwrap();
        for profile in [Profile::Ps4V8, Profile::Ps4V9, Profile::Ps5V1] {
            config.profile = profile;
            assert_eq!(config.validate(), Err("invalid_remote_target".into()));
        }
        config.remote.as_mut().unwrap().device = Some("11".repeat(32));
        config.validate().unwrap();
        config.profile = Profile::Ps4V10;
        assert_eq!(config.validate(), Err("invalid_remote_target".into()));
        config.remote = None;
        config.address = "127.0.0.1".into();
        config.profile = Profile::Ps4V8;
        config.validate().unwrap();
    }
}
pub(super) struct MobileAdapter(pub std::sync::Arc<std::sync::Mutex<HostDetail>>);
impl app_session::SessionAdapter for MobileAdapter {
    fn validate_registration_target(&self, id: &str) -> Result<(), app_session::SessionError> {
        self.validate_connection_target(id)
    }
    fn validate_connection_target(&self, id: &str) -> Result<(), app_session::SessionError> {
        if self.0.lock().unwrap_or_else(|e| e.into_inner()).id == id {
            Ok(())
        } else {
            Err(app_session::SessionError::HostNotFound(id.into()))
        }
    }
}
impl app_session::SessionAdapterExt for MobileAdapter {
    fn resolve_registration_target(
        &self,
        id: &str,
    ) -> Result<HostDetail, app_session::SessionError> {
        self.resolve_connection_target(id)
    }
    fn resolve_connection_target(&self, id: &str) -> Result<HostDetail, app_session::SessionError> {
        use app_session::SessionAdapter;
        self.validate_connection_target(id)?;
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
}
