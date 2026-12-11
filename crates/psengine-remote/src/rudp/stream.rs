//! HTTP和ctrl共享字节流，规格见 docs/protocol/rudp.md。
use super::{Connection, Event};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

pub struct RudpStream {
    connection: Connection,
    token: CancellationToken,
    first_write: bool,
    bytes: Zeroizing<Vec<u8>>,
    offset: usize,
    events: VecDeque<Event>,
    event_bytes: usize,
    read_timeout: Duration,
    write_timeout: Duration,
    ack_progress: bool,
}
impl RudpStream {
    pub fn new(connection: Connection, token: CancellationToken) -> Result<Self> {
        if connection.counters().1.is_none() || connection.is_closed() || connection.is_finished() {
            return Err(RemoteError::Phase("字节流需要已握手连接"));
        }
        Ok(Self {
            connection,
            token,
            first_write: true,
            bytes: Zeroizing::new(Vec::new()),
            offset: 0,
            events: VecDeque::new(),
            event_bytes: 0,
            read_timeout: Duration::from_millis(25),
            write_timeout: Duration::from_secs(2),
            ack_progress: false,
        })
    }
    pub fn set_timeouts(&mut self, read: Duration, write: Duration) {
        self.read_timeout = read;
        self.write_timeout = write;
    }
    pub fn stats(&self) -> super::Stats {
        self.connection.stats()
    }
    pub fn enable_control_frames(&mut self) {
        if self.first_write {
            self.connection.control_stream = Some(super::connection::ControlStreamPhase::Handshake);
        }
    }
    pub fn accept_control_header(&mut self, deadline: Instant) -> Result<()> {
        self.connection.accept_control_header()?;
        self.acknowledge(deadline)
    }
    pub fn take_ack_progress(&mut self) -> bool {
        std::mem::take(&mut self.ack_progress)
    }
    pub fn confirm_switch_delivery(&mut self) -> Result<()> {
        self.connection.confirm_switch_delivery()
    }
    pub fn peer_addr(&self) -> Result<SocketAddr> {
        self.connection.peer_addr()
    }
    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.connection.local_addr()
    }
    pub fn take_event(&mut self) -> Option<Event> {
        let e = self.events.pop_front()?;
        self.event_bytes -= e.size();
        Some(e)
    }
    fn collect(&mut self, event: Event) -> Result<()> {
        let config = self.connection.config();
        match event {
            Event::Data { mut bytes, .. } => {
                if self.bytes.len() - self.offset + bytes.len() > config.event_bytes {
                    bytes.zeroize();
                    return Err(RemoteError::Backpressure);
                }
                self.bytes.drain(..self.offset);
                self.offset = 0;
                self.bytes.extend(&bytes);
                bytes.zeroize();
            }
            Event::Acknowledged(_) => self.ack_progress = true,
            Event::Finished { mut bytes } => {
                bytes.zeroize();
            }
            event => {
                if self.events.len() >= config.events
                    || self.event_bytes + event.size() > config.event_bytes
                {
                    return Err(RemoteError::Backpressure);
                }
                self.event_bytes += event.size();
                self.events.push_back(event);
            }
        }
        Ok(())
    }
    fn service(&mut self, deadline: Instant) -> Result<()> {
        if let Err(error) = self.connection.pump(deadline, &self.token) {
            self.close();
            return Err(error);
        }
        while let Some(event) = self.connection.take_event() {
            if let Err(error) = self.collect(event) {
                self.close();
                return Err(error);
            }
        }
        Ok(())
    }
    fn close(&mut self) {
        self.connection.close();
        self.bytes.zeroize();
        self.offset = 0;
        for event in &mut self.events {
            if let Event::Unknown(packet) = event {
                packet.body.zeroize();
            }
        }
        self.events.clear();
        self.event_bytes = 0;
    }
    pub fn acknowledge(&mut self, deadline: Instant) -> Result<()> {
        self.connection.acknowledge(deadline, &self.token)
    }
    pub fn request_switch(&mut self, deadline: Instant) -> Result<u16> {
        while !self.connection.can_send(34) {
            if Instant::now() >= deadline {
                self.close();
                return Err(RemoteError::Timeout("切换发送窗口"));
            }
            self.service(deadline)?;
            if self.connection.is_finished() {
                self.close();
                return Err(RemoteError::Phase("对端已结束连接"));
            }
            self.token.wait_cancelled(self.connection.config().io_poll);
        }
        self.connection.request_switch(deadline, &self.token)
    }
    /// 仅session/注册使用；持续ctrl握手由调用者发送ACK并继续消费字节。
    pub fn finish_http(&mut self, deadline: Instant) -> Result<()> {
        let result = self.finish_http_inner(deadline);
        if result.is_err() {
            self.close();
        }
        result
    }
    fn check_http_boundary(&mut self) -> Result<()> {
        if self.bytes.len() != self.offset {
            return Err(RemoteError::Invalid("HTTP结束仍有未消费字节"));
        }
        while let Some(event) = self.take_event() {
            let Event::Unknown(mut packet) = event else {
                return Err(RemoteError::Phase("HTTP结束仍有未消费事件"));
            };
            let companion = packet.is_http_companion();
            let kind = packet.kind.number();
            let flags = packet.flags;
            let body_len = packet.body.len();
            packet.body.zeroize();
            if !companion {
                return Err(RemoteError::HttpUnexpectedSegment {
                    kind,
                    flags,
                    body_len,
                });
            }
            log::debug!(
                "PSN HTTP收尾消费伴随段 type=0x{kind:04x} flags=0x{flags:x} len={body_len}"
            );
        }
        Ok(())
    }
    fn finish_http_inner(&mut self, deadline: Instant) -> Result<()> {
        self.check_http_boundary()?;
        self.connection
            .complete_http_response(deadline, &self.token)?;
        // example 有限重发 ACK，遗漏 FINISH 时继续完整响应后的原端口交接。
        let config = self.connection.config().clone();
        for _ in 0..config.handshake_attempts {
            self.acknowledge(deadline)?;
            let end = deadline.min(Instant::now() + config.handshake_wait);
            while !self.connection.is_finished() {
                match self.connection.poll(end, &self.token)? {
                    Some(event) => self.collect(event)?,
                    None => break,
                }
            }
            if self.connection.is_finished() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(RemoteError::Timeout("HTTP FINISH"));
            }
        }
        while let Some(event) = self.connection.take_event() {
            self.collect(event)?;
        }
        self.check_http_boundary()?;
        let missing_finish = !self.connection.is_finished();
        self.connection.finish_http_locally(deadline, &self.token)?;
        if missing_finish {
            log::warn!("PSN RUDP HTTP：FINISH 等待超时，完整响应后继续原端口握手");
        }
        Ok(())
    }
    pub fn into_socket(self) -> Result<UdpSocket> {
        if self.bytes.len() != self.offset {
            return Err(RemoteError::Phase("字节消费后可移交socket"));
        }
        self.connection.into_socket()
    }
    /// 同一控制端口的下一次 INIT 沿用包头和发送边界，接收边界由新 COOKIE 建立。
    pub fn into_next_handshake(self) -> Result<(UdpSocket, super::HandshakeSeed)> {
        let seed = super::HandshakeSeed {
            sequence: self.connection.counters().0,
            header: self.connection.header,
        };
        Ok((self.into_socket()?, seed))
    }
    pub fn write_until(&mut self, input: &[u8], deadline: Instant) -> Result<usize> {
        let result = self.write_inner(input, deadline);
        if result.is_err() {
            self.close();
        }
        result
    }
    fn write_inner(&mut self, input: &[u8], deadline: Instant) -> Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        let overhead = if self.first_write { 22 } else { 10 };
        let count = input
            .len()
            .min(self.connection.config().datagram - overhead);
        while !self.connection.can_send(count + overhead) {
            if Instant::now() >= deadline {
                self.connection.close();
                return Err(RemoteError::Timeout("写入窗口"));
            }
            self.service(deadline)?;
            if self.connection.is_finished() {
                return Err(RemoteError::Phase("对端已结束连接"));
            }
            self.token.wait_cancelled(self.connection.config().io_poll);
        }
        if self.first_write {
            self.connection
                .send_session(&input[..count], deadline, &self.token)?;
            self.first_write = false;
        } else {
            self.connection
                .send_data(&input[..count], deadline, &self.token)?;
        }
        Ok(count)
    }
}
impl Read for RudpStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        let deadline = Instant::now() + self.read_timeout;
        loop {
            // 每次消费也驱动可靠发送，避免连续读取阻塞ACK/重传。
            self.service(deadline).map_err(as_io)?;
            if self.offset < self.bytes.len() {
                let count = output.len().min(self.bytes.len() - self.offset);
                output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
                self.bytes[self.offset..self.offset + count].zeroize();
                self.offset += count;
                return Ok(count);
            }
            if self.connection.is_finished() {
                return Ok(0);
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.token.wait_cancelled(
                self.connection
                    .config()
                    .io_poll
                    .min(deadline.saturating_duration_since(Instant::now())),
            );
        }
    }
}
impl Write for RudpStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_until(bytes, Instant::now() + self.write_timeout)
            .map_err(as_io)
    }
    fn flush(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + self.write_timeout;
        while self.connection.pending_packets() > 0 {
            if Instant::now() >= deadline {
                self.connection.close();
                return Err(as_io(RemoteError::Timeout("发送确认")));
            }
            self.service(deadline).map_err(as_io)?;
            self.token.wait_cancelled(self.connection.config().io_poll);
        }
        Ok(())
    }
}
fn as_io(error: RemoteError) -> io::Error {
    let kind = match error {
        RemoteError::Cancelled => io::ErrorKind::ConnectionAborted,
        RemoteError::Timeout(_) | RemoteError::Exhausted(_) => io::ErrorKind::ConnectionReset,
        RemoteError::Io(ref e) => e.kind(),
        _ => io::ErrorKind::InvalidData,
    };
    io::Error::new(kind, error)
}
