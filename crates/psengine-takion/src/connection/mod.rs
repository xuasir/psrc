//! 单 socket 驱动与生命周期，依据 docs/protocol/takion.md。
mod handshake;
mod io;
use crate::{reliable::*, security::PacketSecurity, wire::*, Result, TakionError, TakionVersion};
use app_core::CancellationToken;
use psengine_crypto::MediaCipher;
use std::{
    collections::VecDeque,
    net::UdpSocket,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    pub handshake_timeout: Duration,
    pub handshake_retry: Duration,
    pub handshake_attempts: u32,
    pub io_poll: Duration,
    pub write_timeout: Duration,
    pub datagram_limit: usize,
    pub event_limit: usize,
    pub event_byte_limit: usize,
    pub postponed_limit: usize,
    pub reliability: ReliabilityConfig,
}
impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            handshake_timeout: Duration::from_secs(30),
            handshake_retry: Duration::from_secs(5),
            handshake_attempts: 3,
            io_poll: Duration::from_millis(20),
            write_timeout: Duration::from_millis(200),
            datagram_limit: 1404,
            event_limit: 64,
            event_byte_limit: 256 * 1024,
            postponed_limit: 32,
            reliability: ReliabilityConfig::default(),
        }
    }
}
impl ConnectionConfig {
    pub fn validate(&self) -> Result<()> {
        self.reliability.validate()?;
        if self.handshake_timeout.is_zero()
            || self.handshake_timeout > Duration::from_secs(120)
            || self.handshake_retry.is_zero()
            || self.handshake_retry > self.handshake_timeout
            || !(1..=10).contains(&self.handshake_attempts)
            || self.io_poll.is_zero()
            || self.io_poll > Duration::from_millis(100)
            || self.write_timeout.is_zero()
            || self.write_timeout > Duration::from_secs(2)
            || !(27..=crate::MAX_DATAGRAM).contains(&self.datagram_limit)
            || !(1..=1024).contains(&self.event_limit)
            || self.event_byte_limit < crate::MAX_MESSAGE
            || self.event_byte_limit > 4 * 1024 * 1024
            || !(1..=32).contains(&self.postponed_limit)
        {
            return Err(TakionError::InvalidConfig("UDP 驱动上限"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportEvent {
    Data(ControlData),
    Acknowledged(u32),
    Av(AvPacket),
    Congestion(Congestion),
    Feedback(FeedbackPacket),
}
impl TransportEvent {
    fn size(&self) -> usize {
        match self {
            Self::Data(d) => d.payload.len(),
            Self::Av(a) => a.payload.len(),
            Self::Feedback(f) => f.payload.len(),
            _ => 0,
        }
    }
}
pub struct TakionConnection {
    socket: Option<UdpSocket>,
    version: TakionVersion,
    config: ConnectionConfig,
    cancel: CancellationToken,
    local: InitParameters,
    peer: InitAck,
    sender: ReliableSender,
    receiver: ReliableReceiver,
    security: PacketSecurity,
    started: Instant,
    events: VecDeque<TransportEvent>,
    event_bytes: usize,
    postponed: VecDeque<ReceivedDatagram>,
    postponed_bytes: usize,
    ack_dirty: bool,
    closed: bool,
    dropped: u64,
}
struct ReceivedDatagram {
    bytes: Vec<u8>,
    at: Instant,
}
impl TakionConnection {
    /// socket 由调用者连接，远程穿透也从同一个入口交接所有权。
    pub fn connect(
        socket: UdpSocket,
        version: TakionVersion,
        config: ConnectionConfig,
        cancel: CancellationToken,
    ) -> Result<Self> {
        let mut random = [0; 4];
        getrandom::getrandom(&mut random)
            .map_err(|_| psengine_crypto::CryptoError::RandomUnavailable)?;
        Self::connect_with_tag(
            socket,
            version,
            config,
            cancel,
            u32::from_be_bytes(random).max(1),
        )
    }
    pub fn connect_with_tag(
        socket: UdpSocket,
        version: TakionVersion,
        config: ConnectionConfig,
        cancel: CancellationToken,
        tag: u32,
    ) -> Result<Self> {
        config.validate()?;
        if tag == 0 {
            return Err(TakionError::InvalidConfig("本地 tag 需要非零"));
        }
        socket.peer_addr()?;
        socket.set_nonblocking(false)?;
        socket.set_write_timeout(Some(config.write_timeout))?;
        let local = InitParameters::client(tag);
        let (peer, postponed) = handshake::run(&socket, &config, &cancel, &local)?;
        let sender = ReliableSender::new(tag, peer.parameters.window, config.reliability.clone())?;
        let receiver = ReliableReceiver::new(peer.parameters.tag, config.reliability.clone())?;
        let postponed_bytes = postponed.iter().map(|p| p.bytes.len()).sum();
        Ok(Self {
            socket: Some(socket),
            version,
            config,
            cancel,
            local,
            peer,
            sender,
            receiver,
            security: PacketSecurity::default(),
            started: Instant::now(),
            events: VecDeque::new(),
            event_bytes: 0,
            postponed,
            postponed_bytes,
            ack_dirty: false,
            closed: false,
            dropped: 0,
        })
    }
    pub fn version(&self) -> TakionVersion {
        self.version
    }
    pub fn local_parameters(&self) -> &InitParameters {
        &self.local
    }
    pub fn peer_parameters(&self) -> &InitParameters {
        &self.peer.parameters
    }
    pub fn dropped_packets(&self) -> u64 {
        self.dropped
    }
    pub fn has_pending_data(&self) -> bool {
        !self.sender.idle()
    }
    pub(crate) fn has_buffered_events(&self) -> bool {
        !self.events.is_empty()
    }
    pub fn socket(&self) -> Result<&UdpSocket> {
        self.socket
            .as_ref()
            .ok_or(TakionError::InvalidPhase("连接已终结"))
    }
    pub fn cancellation(&self) -> &CancellationToken {
        &self.cancel
    }
    pub fn set_datagram_limit(&mut self, size: usize) -> Result<()> {
        if !(27..=crate::MAX_DATAGRAM).contains(&size) {
            return Err(TakionError::InvalidConfig("MTU"));
        }
        self.config.datagram_limit = size;
        Ok(())
    }
    pub fn install_crypto(&mut self, send: MediaCipher, receive: MediaCipher) -> Result<()> {
        self.check_active()?;
        if self.version == TakionVersion::Probe {
            return Err(TakionError::InvalidPhase("探测连接采用明文"));
        }
        self.security.install(send, receive)?;
        let packets = std::mem::take(&mut self.postponed);
        self.postponed_bytes = 0;
        for packet in packets {
            self.ingest_or_drop(&packet.bytes, packet.at)?;
        }
        Ok(())
    }
    pub fn send_data(&mut self, channel: u16, kind: u8, payload: &[u8]) -> Result<(u32, u32)> {
        self.check_active()?;
        let range = self
            .sender
            .enqueue(channel, kind, payload, self.config.datagram_limit)?;
        self.flush()?;
        Ok(range)
    }
    pub fn send_raw_probe(&self, packet: &[u8]) -> Result<()> {
        self.check_active()?;
        if self.version != TakionVersion::Probe {
            return Err(TakionError::InvalidPhase("原始包仅用于探测"));
        }
        io::send(self.socket()?, &self.cancel, packet)
    }
    pub fn send_congestion(&mut self, packet: Congestion) -> Result<()> {
        self.check_active()?;
        let position = self.security.reserve(15)?;
        let mut bytes = packet.encode(position);
        self.security.seal(&mut bytes, position, None)?;
        io::send(self.socket()?, &self.cancel, &bytes)
    }
    pub fn send_feedback(&mut self, state: bool, sequence: u16, payload: &[u8]) -> Result<()> {
        self.check_active()?;
        if !self.security.enabled() {
            return Err(TakionError::InvalidPhase("等待媒体密钥"));
        }
        let mut bytes = feedback_packet(state, sequence, self.security.send_position(), payload)?;
        let position = self.security.reserve(payload.len() + 16)?;
        let end = bytes.len();
        self.security.seal(&mut bytes, position, Some(12..end))?;
        io::send(self.socket()?, &self.cancel, &bytes)
    }
    pub fn send_microphone(&mut self, packet: &crate::microphone::MicrophonePacket) -> Result<()> {
        self.check_active()?;
        if !self.security.enabled() {
            return Err(TakionError::InvalidPhase("等待媒体密钥"));
        }
        let position = self.security.reserve(packet.payload.len() + 16)?;
        let mut bytes = packet.encode(self.version, position)?;
        let start = bytes.len() - packet.payload.len();
        let end = bytes.len();
        self.security.seal(&mut bytes, position, Some(start..end))?;
        io::send(self.socket()?, &self.cancel, &bytes)
    }
    pub fn wait_ack(&mut self, sequence: u32, deadline: Instant) -> Result<()> {
        while self.sender.is_pending(sequence) {
            self.pump(deadline)?;
        }
        Ok(())
    }
    pub fn next_event(&mut self, deadline: Instant) -> Result<TransportEvent> {
        loop {
            self.check_active()?;
            if let Some(event) = self.events.pop_front() {
                self.event_bytes -= event.size();
                return Ok(event);
            }
            self.pump(deadline)?;
        }
    }
    pub fn pump(&mut self, deadline: Instant) -> Result<()> {
        self.check_active()?;
        let result = self.pump_once(deadline);
        if matches!(
            &result,
            Err(TakionError::RetransmissionExhausted(_)
                | TakionError::Io(_)
                | TakionError::Backpressure
                | TakionError::Rejected(_))
        ) {
            self.close();
        }
        result
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.socket.take();
        self.security = PacketSecurity::default();
        self.sender = ReliableSender::new(self.local.tag, 0, self.config.reliability.clone())
            .expect("validated config");
        self.receiver =
            ReliableReceiver::new(self.peer.parameters.tag, self.config.reliability.clone())
                .expect("validated config");
        self.events.clear();
        self.event_bytes = 0;
        self.postponed.clear();
        self.postponed_bytes = 0;
    }
    fn check_active(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(TakionError::Cancelled);
        }
        if self.closed {
            return Err(TakionError::InvalidPhase("连接已终结"));
        }
        Ok(())
    }
    fn emit(&mut self, event: TransportEvent) -> Result<()> {
        let size = event.size();
        if self.events.len() >= self.config.event_limit
            || self.event_bytes + size > self.config.event_byte_limit
        {
            return Err(TakionError::Backpressure);
        }
        self.event_bytes += size;
        self.events.push_back(event);
        Ok(())
    }
}
