//! 后台媒体引擎、命令及有界输出，依据 docs/protocol/senkusha.md。
use super::*;
use crate::{
    senkusha::{ProbeConfig, ProbeResult},
    ConnectionConfig,
};
use app_core::BackgroundTask;
use psengine_crypto::RegistrationCipherFamily;
use std::{
    net::{SocketAddr, UdpSocket},
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
};
use zeroize::Zeroizing;
pub struct MediaStartRequest {
    pub host_id: String,
    pub peer: SocketAddr,
    pub nonce: [u8; 16],
    pub morning: Zeroizing<[u8; 16]>,
    pub family: RegistrationCipherFamily,
    pub session_id: Zeroizing<String>,
    pub options: LaunchOptions,
}
impl std::fmt::Debug for MediaStartRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaStartRequest([REDACTED])")
    }
}
#[derive(Debug, Clone)]
pub enum MediaEngineEvent {
    Preparing {
        host_id: String,
    },
    Probed {
        host_id: String,
        result: ProbeResult,
    },
    Ready {
        host_id: String,
        info: StreamInfo,
    },
    Failed {
        host_id: String,
        reason: String,
    },
    Stopped {
        host_id: String,
        reason: String,
    },
}
#[derive(Debug, Clone)]
pub enum MediaCommand {
    Input(crate::input::InputState),
    Microphone([u8; 40]),
    ResetMicrophone,
    DecoderRejected {
        frame: u16,
    },
    Message {
        channel: u16,
        message: Message,
    },
    Feedback {
        state: bool,
        sequence: u16,
        payload: Vec<u8>,
    },
    Congestion(Congestion),
    Disconnect,
}
pub trait MediaEngine: Send {
    fn install_remote_socket(&mut self, _socket: UdpSocket) -> Result<()> {
        Err(TakionError::InvalidPhase("远程媒体端口待装配"))
    }
    fn activate_remote(&mut self) -> Result<()> {
        Err(TakionError::InvalidPhase("远程媒体激活待装配"))
    }
    fn enabled(&self) -> bool {
        true
    }
    fn start(&mut self, request: MediaStartRequest) -> Result<()>;
    fn poll(&mut self) -> Option<MediaEngineEvent>;
    fn command(&mut self, command: MediaCommand) -> Result<()>;
    fn stop(&mut self);
    fn drain_packets(&mut self, limit: usize) -> Vec<MediaEvent>;
    fn dropped_packets(&self) -> u64;
}
#[derive(Default)]
pub struct DisabledMediaEngine;
impl MediaEngine for DisabledMediaEngine {
    fn enabled(&self) -> bool {
        false
    }
    fn start(&mut self, _: MediaStartRequest) -> Result<()> {
        Err(TakionError::InvalidPhase("媒体引擎待装配"))
    }
    fn poll(&mut self) -> Option<MediaEngineEvent> {
        None
    }
    fn command(&mut self, _: MediaCommand) -> Result<()> {
        Err(TakionError::InvalidPhase("媒体引擎待装配"))
    }
    fn stop(&mut self) {}
    fn drain_packets(&mut self, _: usize) -> Vec<MediaEvent> {
        Vec::new()
    }
    fn dropped_packets(&self) -> u64 {
        0
    }
}
#[derive(Debug, Clone)]
pub struct MediaNetworkConfig {
    pub pipeline: PipelineConfig,
    pub connection: ConnectionConfig,
    pub probe: ProbeConfig,
    pub runtime: MediaRuntimeConfig,
    pub start_timeout: Duration,
    pub probe_port: u16,
    pub media_port: u16,
    pub packet_limit: usize,
    pub packet_byte_limit: usize,
    pub peer_key_policy: PeerKeyAuthentication,
}
impl Default for MediaNetworkConfig {
    fn default() -> Self {
        Self {
            pipeline: PipelineConfig::default(),
            connection: ConnectionConfig::default(),
            probe: ProbeConfig::default(),
            runtime: MediaRuntimeConfig::default(),
            start_timeout: Duration::from_secs(90),
            probe_port: 9297,
            media_port: 9296,
            packet_limit: 256,
            packet_byte_limit: 4 * 1024 * 1024,
            peer_key_policy: PeerKeyAuthentication::HandshakeAccepted,
        }
    }
}
impl MediaNetworkConfig {
    fn validate(&self) -> Result<()> {
        self.connection.validate()?;
        self.probe.validate()?;
        self.runtime.validate()?;
        self.pipeline.validate()?;
        if self.start_timeout.is_zero()
            || self.start_timeout > Duration::from_secs(180)
            || self.media_port == 0
            || self.probe_port == 0
            || !(1..=4096).contains(&self.packet_limit)
            || self.packet_byte_limit < crate::MAX_MESSAGE
            || self.packet_byte_limit > 16 * 1024 * 1024
        {
            return Err(TakionError::InvalidConfig("媒体网络配置"));
        }
        Ok(())
    }
}
pub(super) struct PacketQueue {
    pub packets: VecDeque<MediaEvent>,
    pub bytes: usize,
    pub drops: u64,
}
impl PacketQueue {
    pub fn discard_media(&mut self) {
        self.packets.retain(|event| {
            if matches!(
                event,
                MediaEvent::Av(_)
                    | MediaEvent::Encoded(StreamEvent::Video(_) | StreamEvent::Audio(_))
                    | MediaEvent::Feedback(_)
                    | MediaEvent::Device(_)
            ) {
                self.bytes -= packet_size(event);
                self.drops = self.drops.saturating_add(1);
                false
            } else {
                true
            }
        });
    }
    pub fn discard_video(&mut self) {
        self.packets.retain(|event| {
            if matches!(event, MediaEvent::Encoded(StreamEvent::Video(_))) {
                self.bytes -= packet_size(event);
                self.drops = self.drops.saturating_add(1);
                false
            } else {
                true
            }
        });
    }
    pub fn push(&mut self, event: MediaEvent, config: &MediaNetworkConfig) -> Result<Option<u16>> {
        let size = packet_size(&event);
        let mut lost_video = None;
        while self.packets.len() >= config.packet_limit
            || self.bytes + size > config.packet_byte_limit
        {
            // 输出预算优先保留可靠控制事件，AV 丢弃对外计数。
            if let Some(index) = self.packets.iter().position(droppable) {
                let old = self.packets.remove(index).unwrap();
                if let MediaEvent::Encoded(StreamEvent::Video(v)) = &old {
                    lost_video.get_or_insert(v.frame);
                }
                self.bytes -= packet_size(&old);
                self.drops = self.drops.saturating_add(1);
            } else if droppable(&event) {
                self.drops = self.drops.saturating_add(1);
                return Ok(match event {
                    MediaEvent::Encoded(StreamEvent::Video(v)) => Some(v.frame),
                    _ => lost_video,
                });
            } else {
                return Err(TakionError::Backpressure);
            }
        }
        if lost_video.is_some() {
            // 清理尚未消费的依赖链，随后由 worker 发损坏/IDR 恢复控制。
            self.discard_video();
            if matches!(event, MediaEvent::Encoded(StreamEvent::Video(_))) {
                self.drops = self.drops.saturating_add(1);
                return Ok(lost_video);
            }
        }
        self.bytes += size;
        self.packets.push_back(event);
        Ok(lost_video)
    }
}
pub(super) fn packet_size(e: &MediaEvent) -> usize {
    match e {
        MediaEvent::Av(a) => a.payload.len(),
        MediaEvent::Control(d) => d.payload.len(),
        MediaEvent::Feedback(f) => f.payload.len(),
        MediaEvent::StreamInfo(i) => Message::StreamInfo(i.clone())
            .encode()
            .map_or(crate::MAX_MESSAGE, |b| b.len()),
        MediaEvent::Message(m) => m.encode().map_or(crate::MAX_MESSAGE, |b| b.len()),
        MediaEvent::Encoded(StreamEvent::Video(v)) => v.data.len(),
        MediaEvent::Encoded(StreamEvent::Audio(a)) => a.data.len(),
        MediaEvent::Encoded(StreamEvent::VideoConfig(c)) => c.header.len(),
        MediaEvent::Device(crate::device::DeviceFeedback::Rumble { tail, .. }) => 3 + tail.len(),
        MediaEvent::Device(crate::device::DeviceFeedback::Trigger { raw, .. }) => raw.len(),
        MediaEvent::Device(crate::device::DeviceFeedback::Pad(p)) => p.raw.len(),
        MediaEvent::ProtocolError(s) => s.len(),
        _ => 0,
    }
}
fn droppable(event: &MediaEvent) -> bool {
    matches!(
        event,
        MediaEvent::Av(_)
            | MediaEvent::Encoded(StreamEvent::Video(_) | StreamEvent::Audio(_))
            | MediaEvent::Network(_)
            | MediaEvent::ProtocolError(_)
    )
}
pub(super) struct Active {
    pub task: BackgroundTask,
    pub commands: SyncSender<WorkerCommand>,
    pub events: Receiver<MediaEngineEvent>,
    pub packets: Arc<Mutex<PacketQueue>>,
    remote: bool,
    probed: bool,
    activated: bool,
    ready: bool,
}
pub(super) enum WorkerCommand {
    Media(MediaCommand),
    ActivateRemote,
}
pub struct LanMediaEngine {
    config: MediaNetworkConfig,
    active: Option<Active>,
    remote_socket: Option<UdpSocket>,
}
impl Default for LanMediaEngine {
    fn default() -> Self {
        Self::with_config(MediaNetworkConfig::default())
    }
}
impl LanMediaEngine {
    pub fn with_config(config: MediaNetworkConfig) -> Self {
        Self {
            config,
            active: None,
            remote_socket: None,
        }
    }
}
impl MediaEngine for LanMediaEngine {
    fn install_remote_socket(&mut self, socket: UdpSocket) -> Result<()> {
        if self.active.is_some() || self.remote_socket.is_some() {
            return Err(TakionError::InvalidPhase("停止媒体后可安装远程端口"));
        }
        socket.peer_addr()?;
        self.remote_socket = Some(socket);
        Ok(())
    }
    fn activate_remote(&mut self) -> Result<()> {
        let active = self
            .active
            .as_mut()
            .ok_or(TakionError::InvalidPhase("等待远程媒体探测"))?;
        if !active.remote || !active.probed || active.activated {
            return Err(TakionError::InvalidPhase("远程探测完成后可激活媒体"));
        }
        active
            .commands
            .try_send(WorkerCommand::ActivateRemote)
            .map_err(|_| TakionError::Backpressure)?;
        active.activated = true;
        Ok(())
    }
    fn start(&mut self, request: MediaStartRequest) -> Result<()> {
        self.config.validate()?;
        request.options.validate()?;
        let remote_socket = self.remote_socket.take();
        let remote = remote_socket.is_some();
        self.stop();
        let (tx, rx) = mpsc::sync_channel(32);
        let (events, receiver) = mpsc::sync_channel(16);
        let packets = Arc::new(Mutex::new(PacketQueue {
            packets: VecDeque::new(),
            bytes: 0,
            drops: 0,
        }));
        let output = packets.clone();
        let config = self.config.clone();
        let task = BackgroundTask::spawn(move |cancel| {
            super::worker::run(request, remote_socket, config, cancel, rx, events, output)
        });
        self.active = Some(Active {
            task,
            commands: tx,
            events: receiver,
            packets,
            remote,
            probed: false,
            activated: false,
            ready: false,
        });
        Ok(())
    }
    fn poll(&mut self) -> Option<MediaEngineEvent> {
        let active = self.active.as_mut()?;
        let event = active.events.try_recv().ok()?;
        match &event {
            MediaEngineEvent::Probed { .. } => active.probed = true,
            MediaEngineEvent::Ready { .. } => active.ready = true,
            _ => {}
        }
        Some(event)
    }
    fn command(&mut self, command: MediaCommand) -> Result<()> {
        if let MediaCommand::Input(state) = &command {
            state.validate()?;
        }
        let active = self
            .active
            .as_ref()
            .ok_or(TakionError::InvalidPhase("等待媒体启动"))?;
        if active.remote && !active.ready {
            return Err(TakionError::InvalidPhase("媒体就绪后可提交媒体命令"));
        }
        // 入队与视频回收共用队列锁，播放器随后取包即可观察拒绝边界。
        let mut rejected_queue = matches!(&command, MediaCommand::DecoderRejected { .. })
            .then(|| active.packets.lock().unwrap_or_else(|e| e.into_inner()));
        active
            .commands
            .try_send(WorkerCommand::Media(command))
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => TakionError::Backpressure,
                mpsc::TrySendError::Disconnected(_) => TakionError::InvalidPhase("媒体已结束"),
            })?;
        if let Some(queue) = rejected_queue.as_mut() {
            queue.discard_video();
        }
        Ok(())
    }
    fn stop(&mut self) {
        self.remote_socket = None;
        if let Some(mut active) = self.active.take() {
            active.task.request_stop();
            let _ = active.task.join();
        }
    }
    fn drain_packets(&mut self, limit: usize) -> Vec<MediaEvent> {
        let Some(a) = &self.active else {
            return Vec::new();
        };
        let mut q = a.packets.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for _ in 0..limit.min(4096) {
            let Some(event) = q.packets.pop_front() else {
                break;
            };
            q.bytes -= packet_size(&event);
            out.push(event);
        }
        out
    }
    fn dropped_packets(&self) -> u64 {
        self.active.as_ref().map_or(0, |a| {
            a.packets.lock().unwrap_or_else(|e| e.into_inner()).drops
        })
    }
}
impl Drop for LanMediaEngine {
    fn drop(&mut self) {
        self.stop();
    }
}
#[cfg(test)]
mod tests;
