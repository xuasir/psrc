//! 控制上下文交接与媒体事件生命周期，依据 docs/protocol/senkusha.md。
use super::*;
use app_core::RemotePlayProtocolProfile as Profile;
use psengine_crypto::RegistrationCipherFamily as Family;
use psengine_takion::{
    launch::{LaunchOptions, VideoCodec, VideoOptions},
    media::*,
    protocol::StreamInfo,
    senkusha::ProbeResult,
    TakionVersion,
};
use zeroize::Zeroizing;
impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    /// 正式装配注入真实媒体引擎；测试构造保持显式依赖。
    pub fn with_media_engine(mut self, engine: Box<dyn MediaEngine>) -> Self {
        self.media_engine = engine;
        self
    }
    pub fn configure_media_engine(
        &mut self,
        engine: Box<dyn MediaEngine>,
    ) -> Result<(), SessionError> {
        if self.snapshot.active_host_id.is_some() || self.snapshot.control_ready {
            return Err(SessionError::InvalidOperation(
                "媒体引擎在连接前配置".into(),
            ));
        }
        self.stop_media();
        self.media_engine = engine;
        Ok(())
    }
    pub fn configure_media(&mut self, video: VideoOptions) -> Result<(), SessionError> {
        video
            .validate()
            .map_err(|e| SessionError::InvalidOperation(e.to_string()))?;
        if self.snapshot.control_ready {
            return Err(SessionError::InvalidOperation(
                "媒体参数在连接前配置".into(),
            ));
        }
        self.media_video = video;
        Ok(())
    }
    pub fn media_stream_info(&self) -> Option<&StreamInfo> {
        self.media_info.as_ref()
    }
    pub fn media_probe_result(&self) -> Option<&ProbeResult> {
        self.media_probe.as_ref()
    }
    pub fn media_dropped_packets(&self) -> u64 {
        self.media_engine.dropped_packets()
    }
    pub fn drain_media_packets(&mut self, limit: usize) -> Vec<MediaEvent> {
        let events = self.media_engine.drain_packets(limit);
        for event in &events {
            if let MediaEvent::StreamInfo(info) = event {
                self.media_info = Some(info.clone());
            }
        }
        events
    }
    pub fn send_media_command(&mut self, command: MediaCommand) -> Result<(), SessionError> {
        self.media_engine
            .command(command)
            .map_err(|e| SessionError::InvalidOperation(e.to_string()))
    }
    pub fn update_input(
        &mut self,
        state: psengine_takion::input::InputState,
    ) -> Result<(), SessionError> {
        self.send_media_command(MediaCommand::Input(state))
    }
    pub fn send_encoded_microphone(&mut self, unit: [u8; 40]) -> Result<(), SessionError> {
        self.send_media_command(MediaCommand::Microphone(unit))
    }
    pub fn reset_microphone_history(&mut self) -> Result<(), SessionError> {
        self.send_media_command(MediaCommand::ResetMicrophone)
    }
    pub fn report_video_decode_rejection(&mut self, frame: u16) -> Result<(), SessionError> {
        self.send_media_command(MediaCommand::DecoderRejected { frame })
    }
    pub fn poll_media_signal(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let Some(event) = self.media_engine.poll() else {
            return Ok(self.accepted());
        };
        let host_id = match &event {
            MediaEngineEvent::Preparing { host_id }
            | MediaEngineEvent::Probed { host_id, .. }
            | MediaEngineEvent::Ready { host_id, .. }
            | MediaEngineEvent::Failed { host_id, .. }
            | MediaEngineEvent::Stopped { host_id, .. } => host_id,
        };
        if self.snapshot.active_host_id.as_deref() != Some(host_id.as_str())
            || !self.snapshot.control_ready
        {
            return Ok(self.accepted());
        }
        match event {
            MediaEngineEvent::Preparing { .. } => {
                self.snapshot.message = Some("正在探测并建立媒体协议".into());
            }
            MediaEngineEvent::Probed { result, .. } => {
                self.snapshot.message = Some(format!(
                    "媒体网络参数就绪：MTU {}/{}，RTT {}µs",
                    result.mtu_in,
                    result.mtu_out,
                    result.rtt.as_micros()
                ));
                self.media_probe = Some(result);
                if self.remote.is_some() {
                    if let Err(error) = self.remote_probed() {
                        self.remote_failed(error.to_string());
                    }
                }
            }
            MediaEngineEvent::Ready { info, .. } => {
                if self.remote.is_some() {
                    if let Err(error) = self.remote_media_ready() {
                        self.remote_failed(error.to_string());
                        self.bump_updated_at();
                        return Ok(self.accepted());
                    }
                }
                self.media_info = Some(info);
                self.snapshot.phase = app_core::SessionPhase::Streaming;
                self.snapshot.message = Some("媒体协议协商就绪".into());
            }
            MediaEngineEvent::Failed { reason, .. } | MediaEngineEvent::Stopped { reason, .. } => {
                self.interrupt_media(reason);
            }
        }
        self.bump_updated_at();
        Ok(self.accepted())
    }
    pub(super) fn stop_media(&mut self) {
        self.media_engine.stop();
        self.media_probe = None;
        self.media_info = None;
    }
    pub(super) fn interrupt_media(&mut self, reason: String) {
        if self.remote.is_some() {
            self.remote_failed(reason);
            return;
        }
        let execution = self.control_engine.execute(
            psengine_ctrl::ControlSessionCommand::ReportTransportInterruption {
                reason: reason.clone(),
            },
        );
        if let Ok(execution @ psengine_ctrl::ControlSessionExecutionResult::Interrupted { .. }) =
            execution
        {
            self.apply_control_execution(execution);
        } else {
            self.stop_media();
            self.snapshot.phase = app_core::SessionPhase::Error;
            self.snapshot.control_ready = false;
            self.snapshot.message = Some(reason.clone());
            self.snapshot.recovery.interrupted = true;
            self.snapshot.recovery.interruption_reason = Some(reason);
        }
    }
    pub(super) fn start_media_after_control(
        &mut self,
        context: &psengine_ctrl::ControlSessionContext,
    ) -> Result<(), SessionError> {
        let error = |reason: &str| SessionError::InvalidOperation(reason.into());
        let launch = self
            .latest_launch_request
            .as_ref()
            .ok_or_else(|| error("媒体启动需要当前会话凭据"))?;
        let nonce = context
            .session_nonce
            .ok_or_else(|| error("媒体启动需要控制会话 nonce"))?;
        let peer = context
            .peer_address
            .ok_or_else(|| error("媒体启动需要控制连接的真实端点"))?;
        let session = context
            .identity
            .as_ref()
            .ok_or_else(|| error("媒体启动需要主机会话 ID"))?;
        if launch.credentials.rp_key.len() != 32
            || !launch
                .credentials
                .rp_key
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(error("媒体会话密钥需要 16 字节十六进制"));
        }
        let mut morning = Zeroizing::new([0; 16]);
        for (i, byte) in morning.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&launch.credentials.rp_key[i * 2..i * 2 + 2], 16)
                .map_err(|_| error("媒体密钥解析"))?;
        }
        let version = if context.profile == Profile::Ps5V1 {
            TakionVersion::Ps5
        } else {
            TakionVersion::Ps4
        };
        let family = match context.profile {
            Profile::Ps4V8 | Profile::Ps4V9 => Family::Ps4Legacy,
            Profile::Ps4V10 => Family::Ps4Modern,
            Profile::Ps5V1 => Family::Ps5,
        };
        let codec = match context.options.video_codec {
            psengine_ctrl::ControlVideoCodec::H264 => VideoCodec::H264,
            psengine_ctrl::ControlVideoCodec::Hevc => VideoCodec::Hevc,
            psengine_ctrl::ControlVideoCodec::HevcHdr => VideoCodec::HevcHdr,
        };
        let v = &self.media_video;
        self.media_engine
            .start(MediaStartRequest {
                host_id: launch.host_id.clone(),
                peer,
                nonce,
                morning,
                family,
                session_id: Zeroizing::new(session.value.clone()),
                options: LaunchOptions {
                    version,
                    width: v.width,
                    height: v.height,
                    fps: v.fps,
                    bitrate_kbps: v.bitrate_kbps,
                    mtu_in: 1454,
                    mtu_out: 1454,
                    rtt: std::time::Duration::from_micros(1000),
                    codec,
                    dualsense: context.options.dualsense,
                },
            })
            .map_err(|e| SessionError::InvalidOperation(e.to_string()))
    }
}
