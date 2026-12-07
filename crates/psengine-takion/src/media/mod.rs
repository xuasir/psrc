//! 真实媒体启动/运行，依据 docs/protocol/senkusha.md。
mod engine;
mod negotiation;
mod pipeline;
mod start;
mod worker;
use crate::{
    launch::{AudioFormat, LaunchOptions},
    protocol::{Message, StreamInfo},
    wire::*,
    Result, TakionConnection, TakionError, TransportEvent,
};
pub use engine::*;
pub use negotiation::{AudioNegotiation, NegotiatedAudioChannel};
pub use pipeline::{PipelineConfig, StreamPipeline};
use psengine_crypto::{PeerKeyAuthentication, SessionCipher};
pub use psengine_stream::{EncodedAudio, EncodedVideo, StreamEvent};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
#[derive(Debug, Clone, PartialEq)]
pub enum MediaEvent {
    Av(AvPacket),
    Control(ControlData),
    Message(Message),
    StreamInfo(StreamInfo),
    Congestion(Congestion),
    Feedback(FeedbackPacket),
    Disconnected(String),
    Encoded(StreamEvent),
    Device(crate::device::DeviceFeedback),
    Network(psengine_stream::stats::CongestionReport),
    ProtocolError(String),
    AudioChannelPending {
        kind: u8,
        codec: u8,
        unit_size: u8,
        format: Option<AudioFormat>,
        raw_pcm: Option<bool>,
    },
}
#[derive(Debug, Clone)]
pub struct MediaRuntimeConfig {
    pub heartbeat: Duration,
    pub idle_timeout: Duration,
    pub early_packet_limit: usize,
    pub early_byte_limit: usize,
}
impl Default for MediaRuntimeConfig {
    fn default() -> Self {
        Self {
            heartbeat: Duration::from_secs(1),
            idle_timeout: Duration::from_secs(10),
            early_packet_limit: 32,
            early_byte_limit: 256 * 1024,
        }
    }
}
impl MediaRuntimeConfig {
    fn validate(&self) -> Result<()> {
        if self.heartbeat.is_zero()
            || self.heartbeat > Duration::from_secs(5)
            || self.idle_timeout < self.heartbeat
            || self.idle_timeout > Duration::from_secs(120)
            || !(1..=256).contains(&self.early_packet_limit)
            || !(crate::MAX_MESSAGE..=4 * 1024 * 1024).contains(&self.early_byte_limit)
        {
            return Err(TakionError::InvalidConfig("媒体运行配置"));
        }
        Ok(())
    }
}
pub struct MediaSession {
    connection: TakionConnection,
    stream_info: StreamInfo,
    audio: AudioNegotiation,
    config: MediaRuntimeConfig,
    early: VecDeque<MediaEvent>,
    early_drops: u64,
    last_receive: Instant,
    next_heartbeat: Instant,
    closed: bool,
}
impl MediaSession {
    pub fn start(
        connection: TakionConnection,
        options: &LaunchOptions,
        session_id: &str,
        cipher: &SessionCipher,
        policy: PeerKeyAuthentication,
        config: MediaRuntimeConfig,
        deadline: Instant,
    ) -> Result<Self> {
        options.validate()?;
        config.validate()?;
        if session_id.is_empty()
            || session_id.len() > 256
            || session_id.contains('\0')
            || connection.version() != options.version
        {
            return Err(TakionError::InvalidConfig("媒体会话上下文"));
        }
        start::run(
            connection, options, session_id, cipher, policy, config, deadline,
        )
    }
    pub fn stream_info(&self) -> &StreamInfo {
        &self.stream_info
    }
    pub fn early_dropped_packets(&self) -> u64 {
        self.early_drops
    }
    pub fn audio_format(&self) -> AudioFormat {
        self.audio.primary
    }
    pub fn audio_negotiation(&self) -> &AudioNegotiation {
        &self.audio
    }
    pub fn connection(&self) -> &TakionConnection {
        &self.connection
    }
    pub(crate) fn has_buffered_events(&self) -> bool {
        !self.early.is_empty() || self.connection.has_buffered_events()
    }
    pub fn send_message(&mut self, channel: u16, message: Message) -> Result<()> {
        if self.closed {
            return Err(TakionError::InvalidPhase("媒体已结束"));
        }
        self.connection.send_data(channel, 0, &message.encode()?)?;
        Ok(())
    }
    pub fn request_idr(&mut self) -> Result<()> {
        self.send_message(2, Message::IdrRequest)
    }
    pub fn report_corrupt(&mut self, start: u16, end: u16) -> Result<()> {
        self.send_message(
            2,
            Message::CorruptFrame {
                start: start as u32,
                end: end as u32,
            },
        )
    }
    pub fn send_feedback(&mut self, state: bool, sequence: u16, payload: &[u8]) -> Result<()> {
        self.connection.send_feedback(state, sequence, payload)
    }
    pub fn send_congestion(&mut self, packet: Congestion) -> Result<()> {
        self.connection.send_congestion(packet)
    }
    pub fn send_microphone(&mut self, packet: &crate::microphone::MicrophonePacket) -> Result<()> {
        self.connection.send_microphone(packet)
    }
    pub fn next_event(&mut self, deadline: Instant) -> Result<MediaEvent> {
        self.check_live(Instant::now())?;
        // 缓存交付与取消共享提交点，结束后立即释放早到媒体。
        let cancel = self.connection.cancellation().clone();
        let early = match cancel.commit_if_active(|| self.early.pop_front()) {
            Some(event) => event,
            None => {
                self.finish();
                return Err(TakionError::Cancelled);
            }
        };
        if let Some(event) = early {
            if let MediaEvent::Message(Message::StreamInfo(info)) = event {
                return self.accept_info(info).inspect_err(|_| self.finish());
            }
            return Ok(event);
        }
        loop {
            let now = Instant::now();
            self.check_live(now)?;
            if now >= self.next_heartbeat {
                if let Err(error) = self.send_message(1, Message::Heartbeat) {
                    self.finish();
                    return Err(error);
                }
                self.next_heartbeat = now + self.config.heartbeat;
            }
            if now >= deadline {
                return Err(TakionError::Timeout("媒体事件"));
            }
            let until = deadline
                .min(self.next_heartbeat)
                .min(self.last_receive + self.config.idle_timeout);
            match self.connection.next_event(until) {
                Ok(event) => {
                    self.last_receive = Instant::now();
                    match self.convert(event) {
                        Ok(Some(event)) => return Ok(event),
                        Ok(None) => {}
                        Err(error) => {
                            self.finish();
                            return Err(error);
                        }
                    }
                }
                Err(TakionError::Timeout(_)) => continue,
                Err(e) => {
                    self.finish();
                    return Err(e);
                }
            }
        }
    }
    pub fn disconnect(&mut self, deadline: Instant) -> Result<()> {
        let result = (|| {
            let (_, seq) = self.connection.send_data(
                1,
                0,
                &Message::Disconnect {
                    reason: "Client Disconnecting".into(),
                    extended: None,
                }
                .encode()?,
            )?;
            self.connection.wait_ack(seq, deadline)
        })();
        self.finish();
        result
    }
    fn check_live(&mut self, now: Instant) -> Result<()> {
        if self.closed {
            return Err(TakionError::InvalidPhase("媒体已结束"));
        }
        if self.connection.cancellation().is_cancelled() {
            self.finish();
            return Err(TakionError::Cancelled);
        }
        if now >= self.last_receive + self.config.idle_timeout {
            self.finish();
            return Err(TakionError::Timeout("媒体空闲"));
        }
        Ok(())
    }
    fn finish(&mut self) {
        self.closed = true;
        self.early.clear();
        self.connection.close();
    }
    fn convert(&mut self, event: TransportEvent) -> Result<Option<MediaEvent>> {
        Ok(match event {
            TransportEvent::Acknowledged(_) => None,
            TransportEvent::Av(a) => Some(MediaEvent::Av(a)),
            TransportEvent::Congestion(c) => Some(MediaEvent::Congestion(c)),
            TransportEvent::Feedback(f) => Some(MediaEvent::Feedback(f)),
            TransportEvent::Data(d) if d.kind != 0 => Some(MediaEvent::Control(d)),
            TransportEvent::Data(d) => {
                let message = Message::decode(&d.payload)?;
                match message {
                    Message::Heartbeat => None,
                    Message::Disconnect { reason, .. } => {
                        self.finish();
                        Some(MediaEvent::Disconnected(reason))
                    }
                    Message::StreamInfo(info) => Some(self.accept_info(info)?),
                    m => Some(MediaEvent::Message(m)),
                }
            }
        })
    }
    fn accept_info(&mut self, info: StreamInfo) -> Result<MediaEvent> {
        let audio = info.validate_media()?;
        self.send_message(9, Message::StreamInfoAck)?;
        self.audio = audio;
        self.stream_info = info.clone();
        Ok(MediaEvent::StreamInfo(info))
    }
}
