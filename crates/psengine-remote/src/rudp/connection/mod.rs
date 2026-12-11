//! 单一 UDP 所有权、握手和可靠驱动，规格见 docs/protocol/rudp.md。
use super::{
    reliable::{Receiver, Sender},
    wire::{self, Kind, Packet},
    Config, Event, Stats,
};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use std::{
    collections::VecDeque,
    net::{SocketAddr, UdpSocket},
    time::Instant,
};
use zeroize::Zeroize;
mod driver;
mod handshake;

#[derive(Debug, Clone, Copy)]
pub struct HandshakeSeed {
    pub sequence: u16,
    pub header: u32,
}
impl HandshakeSeed {
    pub fn random() -> Result<Self> {
        let mut bytes = [0; 6];
        getrandom::getrandom(&mut bytes).map_err(|_| RemoteError::Config("握手随机源"))?;
        Ok(Self {
            sequence: 0x1ff + u16::from_be_bytes(bytes[..2].try_into().unwrap()) % 0x5e00,
            header: u32::from_be_bytes(bytes[2..].try_into().unwrap()),
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    New,
    Open,
    Finished,
    Closed,
}
#[derive(PartialEq, Eq)]
pub(super) enum ControlStreamPhase {
    Handshake,
    Established,
}

pub struct Connection {
    socket: Option<UdpSocket>,
    config: Config,
    phase: Phase,
    pub(super) header: u32,
    sender: Sender,
    receiver: Receiver,
    events: VecDeque<Event>,
    event_bytes: usize,
    stats: Stats,
    switch: Option<(u16, Instant)>,
    pub(super) control_stream: Option<ControlStreamPhase>,
}
impl Connection {
    /// 接收上游已连接的真实 socket，保留端口、对端和所有权。
    pub fn new(socket: UdpSocket, config: Config) -> Result<Self> {
        config.validate()?;
        socket.peer_addr()?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket: Some(socket),
            config,
            phase: Phase::New,
            header: 0,
            sender: Sender::new(0),
            receiver: Receiver::new(None),
            events: VecDeque::new(),
            event_bytes: 0,
            stats: Stats::default(),
            switch: None,
            control_stream: None,
        })
    }
    pub fn config(&self) -> &Config {
        &self.config
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.socket()?.local_addr()?)
    }
    pub fn peer_addr(&self) -> Result<SocketAddr> {
        Ok(self.socket()?.peer_addr()?)
    }
    pub fn counters(&self) -> (u16, Option<u16>) {
        (self.sender.next, self.receiver.next)
    }
    pub fn is_finished(&self) -> bool {
        self.phase == Phase::Finished
    }
    pub fn is_closed(&self) -> bool {
        self.phase == Phase::Closed
    }
    pub fn pending_packets(&self) -> usize {
        self.sender.packets.len()
    }
    fn socket(&self) -> Result<&UdpSocket> {
        self.socket
            .as_ref()
            .ok_or(RemoteError::Phase("socket已回收"))
    }
    fn active(&mut self, token: &CancellationToken) -> Result<()> {
        if token.is_cancelled() {
            self.close();
            return Err(RemoteError::Cancelled);
        }
        if self.phase == Phase::Closed {
            return Err(RemoteError::Phase("连接已关闭"));
        }
        Ok(())
    }
    fn remaining(
        &mut self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<std::time::Duration> {
        self.active(token)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(RemoteError::Timeout("I/O截止时间"))
        } else {
            Ok(remaining)
        }
    }
    fn send_raw(
        &mut self,
        bytes: &[u8],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        loop {
            let wait = self.remaining(deadline, token)?.min(self.config.io_poll);
            match self.socket()?.send(bytes) {
                Ok(n) if n == bytes.len() => return Ok(()),
                Ok(_) => return Err(RemoteError::Phase("UDP部分写入")),
                Err(e) if retryable(&e) => {
                    token.wait_cancelled(wait);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    pub fn can_send(&self, encoded_bytes: usize) -> bool {
        self.phase == Phase::Open
            && self.sender.packets.len() < self.config.send_packets
            && self.sender.bytes + encoded_bytes <= self.config.send_bytes
    }
    fn reliable(
        &mut self,
        packets: &[Packet],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<u16> {
        self.active(token)?;
        if self.phase != Phase::Open {
            return Err(RemoteError::Phase("发送需要已握手连接"));
        }
        let bytes = wire::encode(packets)?;
        if bytes.len() > self.config.datagram {
            return Err(RemoteError::Invalid("发送datagram超限"));
        }
        let sequence = self
            .sender
            .push(bytes.clone(), &self.config, Instant::now())?;
        if let Err(error) = self.send_raw(&bytes, deadline, token) {
            self.close();
            return Err(error);
        }
        Ok(sequence)
    }
    pub fn send_data(
        &mut self,
        bytes: &[u8],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<u16> {
        self.reliable(
            &[Packet::data_packet(self.sender.next, bytes)?],
            deadline,
            token,
        )
    }
    pub fn send_session(
        &mut self,
        bytes: &[u8],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<u16> {
        self.reliable(
            &Packet::session(
                self.sender.next,
                self.receiver
                    .next
                    .ok_or(RemoteError::Phase("缺少接收边界"))?,
                bytes,
            )?,
            deadline,
            token,
        )
    }
    pub fn request_switch(&mut self, deadline: Instant, token: &CancellationToken) -> Result<u16> {
        if self.switch.is_some() {
            return Err(RemoteError::Phase("切换等待确认"));
        }
        let mut random = [0; 16];
        getrandom::getrandom(&mut random).map_err(|_| RemoteError::Config("切换随机源"))?;
        let sequence =
            self.reliable(&[Packet::switch(self.sender.next, random)], deadline, token)?;
        self.switch = Some((sequence.wrapping_add(1), deadline));
        Ok(sequence)
    }
    pub(super) fn confirm_switch_delivery(&mut self) -> Result<()> {
        // 收到 0x0034 也证明主机已处理请求，可退休仍在途的切换包。
        if let Some((boundary, _)) = self.switch.take() {
            self.sender.acknowledgment(boundary)?;
        }
        Ok(())
    }
    pub(super) fn accept_control_header(&mut self) -> Result<()> {
        if self.control_stream != Some(ControlStreamPhase::Handshake) || self.phase != Phase::Open {
            return Err(RemoteError::Phase("需要持续控制握手响应"));
        }
        // 收到完整的 ctrl HTTP 200 后，请求已经送达。此时还没有发送二进制控制帧。
        self.sender = Sender::new(self.sender.next);
        self.control_stream = Some(ControlStreamPhase::Established);
        Ok(())
    }
    pub fn acknowledge(&mut self, deadline: Instant, token: &CancellationToken) -> Result<()> {
        self.active(token)?;
        let remote_next = self
            .receiver
            .next
            .ok_or(RemoteError::Phase("缺少接收边界"))?;
        let bytes = wire::encode(&[Packet::ack(self.sender.next, remote_next)])?;
        if let Err(error) = self.send_raw(&bytes, deadline, token) {
            self.close();
            return Err(error);
        }
        Ok(())
    }
    pub fn take_event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        self.event_bytes -= event.size();
        Some(event)
    }
    /// 超过轮询截止时间返回 None；可靠缺口与重传超时通过错误表达。
    pub fn poll(&mut self, deadline: Instant, token: &CancellationToken) -> Result<Option<Event>> {
        loop {
            self.active(token)?;
            if let Some(event) = self.take_event() {
                return Ok(Some(event));
            }
            if Instant::now() >= deadline || self.phase == Phase::Finished {
                return Ok(None);
            }
            self.pump(deadline, token)?;
            if self.events.is_empty() {
                token.wait_cancelled(
                    self.config
                        .io_poll
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
        }
    }
    pub fn into_socket(mut self) -> Result<UdpSocket> {
        if self.phase != Phase::Finished || !self.events.is_empty() {
            return Err(RemoteError::Phase("消费FINISH后可移交socket"));
        }
        Ok(self
            .socket
            .take()
            .ok_or(RemoteError::Phase("socket已回收"))?)
    }
    pub(super) fn complete_http_response(
        &mut self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        self.remaining(deadline, token)?;
        if !matches!(self.phase, Phase::Open | Phase::Finished)
            || self.receiver.has_gap()
            || !self.events.is_empty()
            || self.switch.is_some()
        {
            return Err(RemoteError::Phase("完整HTTP响应后可结束RUDP事务"));
        }
        // 完整响应证明请求送达；等待 FINISH 前退休旧请求，保留收尾 ACK 的发送序号。
        self.sender = Sender::new(self.sender.next);
        Ok(())
    }
    pub(super) fn finish_http_locally(
        &mut self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        // 移交前重新检查取消、总期限和接收边界。
        self.complete_http_response(deadline, token)?;
        self.phase = Phase::Finished;
        Ok(())
    }
    pub fn close(&mut self) {
        self.socket = None;
        self.phase = Phase::Closed;
        self.switch = None;
        self.sender = Sender::new(0);
        self.receiver = Receiver::new(None);
        for event in &mut self.events {
            match event {
                Event::Data { bytes, .. } | Event::Finished { bytes } => bytes.zeroize(),
                Event::Unknown(p) => p.body.zeroize(),
                _ => {}
            }
        }
        self.events.clear();
        self.event_bytes = 0;
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}
pub(super) fn retryable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}
