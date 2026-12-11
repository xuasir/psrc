//! 短读超时、认证入口与驱动发送，依据 docs/protocol/takion.md。
use super::*;
use std::io::ErrorKind;
pub(super) fn send(socket: &UdpSocket, cancel: &CancellationToken, bytes: &[u8]) -> Result<()> {
    if bytes.len() > crate::MAX_DATAGRAM {
        return Err(TakionError::InvalidPacket("UDP 超限"));
    }
    let result = cancel
        .commit_if_active(|| socket.send(bytes))
        .ok_or(TakionError::Cancelled)??;
    if result != bytes.len() {
        return Err(std::io::Error::new(ErrorKind::WriteZero, "UDP 短写").into());
    }
    Ok(())
}
pub(super) fn receive(
    socket: &UdpSocket,
    cancel: &CancellationToken,
    deadline: Instant,
    poll: Duration,
) -> Result<Option<Vec<u8>>> {
    if cancel.is_cancelled() {
        return Err(TakionError::Cancelled);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Ok(None);
    }
    socket.set_read_timeout(Some(remaining.min(poll).max(Duration::from_micros(1))))?;
    let mut buffer = vec![0; crate::MAX_DATAGRAM + 1];
    match socket.recv(&mut buffer) {
        Ok(size) => {
            if cancel.is_cancelled() {
                return Err(TakionError::Cancelled);
            }
            buffer.truncate(size);
            Ok(Some(buffer))
        }
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}
impl TakionConnection {
    pub(super) fn flush(&mut self) -> Result<()> {
        self.check_active()?;
        let now = self.started.elapsed();
        let socket = self
            .socket
            .as_ref()
            .ok_or(TakionError::InvalidPhase("连接已终结"))?;
        let cancel = &self.cancel;
        self.sender
            .retransmit(now, |bytes| send(socket, cancel, bytes))?;
        let security = &mut self.security;
        let tag = self.peer.parameters.tag;
        self.sender.transmit(
            now,
            |f, size| {
                let pos = security.reserve(size)?;
                let mut bytes =
                    control_packet(tag, pos, Chunk::Data, u8::from(f.last), &f.encode())?;
                security.seal(&mut bytes, pos, None)?;
                Ok(bytes)
            },
            |bytes| send(socket, cancel, bytes),
        )?;
        if self.ack_dirty {
            let ack = self.receiver.ack().encode()?;
            let pos = self.security.reserve(17 + ack.len())?;
            let mut bytes = control_packet(tag, pos, Chunk::Ack, 0, &ack)?;
            self.security.seal(&mut bytes, pos, None)?;
            send(socket, cancel, &bytes)?;
            self.ack_dirty = false;
        }
        Ok(())
    }
    pub(super) fn pump_once(&mut self, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline {
            return Err(TakionError::Timeout("UDP 事件"));
        }
        self.flush()?;
        let ready = self.postponed.iter().position(|packet| {
            let bytes = &packet.bytes;
            self.version == TakionVersion::Probe
                || self.security.enabled()
                || ControlPacket::parse(bytes).is_ok_and(|p| p.mac == [0; 4] && p.key_low == 0)
        });
        if let Some(index) = ready {
            let packet = self.postponed.remove(index).unwrap();
            self.postponed_bytes -= packet.bytes.len();
            self.ingest_or_drop(&packet.bytes, packet.at)?;
            self.flush()?;
            return Ok(());
        }
        let retx = self
            .sender
            .deadline()
            .map(|d| self.started + d)
            .unwrap_or(deadline);
        let read_deadline = deadline.min(retx.max(Instant::now() + Duration::from_micros(1)));
        if let Some(bytes) = receive(
            self.socket()?,
            &self.cancel,
            read_deadline,
            self.config.io_poll,
        )? {
            self.ingest_or_drop(&bytes, Instant::now())?;
        }
        self.flush()
    }
    pub(super) fn ingest_or_drop(&mut self, bytes: &[u8], received_at: Instant) -> Result<()> {
        match self.ingest(bytes, received_at) {
            Err(
                TakionError::InvalidPacket(_)
                | TakionError::IdentityMismatch
                | TakionError::FutureAck
                | TakionError::AmbiguousSequence
                | TakionError::ReceiveWindow
                | TakionError::Crypto(_),
            ) => {
                self.dropped = self.dropped.saturating_add(1);
                Ok(())
            }
            r => r,
        }
    }
    fn ingest(&mut self, bytes: &[u8], received_at: Instant) -> Result<()> {
        let ty = packet_type(bytes)?;
        if bytes.len() > crate::MAX_DATAGRAM {
            return Err(TakionError::InvalidPacket("UDP 超限"));
        }
        let mut payload = None;
        let control = if ty == 0 {
            let p = ControlPacket::parse(bytes)?;
            if p.tag != self.local.tag {
                return Err(TakionError::IdentityMismatch);
            }
            Some(p)
        } else {
            None
        };
        let av = if matches!(ty, 2 | 3) {
            let h = AvHeader::parse(self.version, bytes)?;
            payload = Some(h.payload_offset..bytes.len());
            Some(h)
        } else {
            None
        };
        let congestion = if ty == 5 {
            Some(Congestion::parse(bytes)?)
        } else {
            None
        };
        if matches!(ty, 1 | 6) {
            if bytes.len() < 12 {
                return Err(TakionError::InvalidPacket("反馈头"));
            }
            payload = Some(12..bytes.len());
        }
        if !self.security.enabled() && self.version != TakionVersion::Probe {
            let plain_control = control.as_ref().is_some_and(|p| {
                p.mac == [0; 4] && p.key_low == 0 && matches!(p.chunk, Chunk::Data | Chunk::Ack)
            });
            if !plain_control {
                if self.postponed.len() >= self.config.postponed_limit
                    || self.postponed_bytes + bytes.len() > self.config.event_byte_limit
                {
                    return Err(TakionError::ReceiveWindow);
                }
                self.postponed_bytes += bytes.len();
                self.postponed.push_back(ReceivedDatagram {
                    bytes: bytes.to_vec(),
                    at: received_at,
                });
                return Ok(());
            }
        }
        // Probe 的 AV 是明文；媒体运行期按 position+16 解密。
        if self.version == TakionVersion::Probe {
            payload = None;
        }
        let fragment = if let Some(p) = &control {
            if p.chunk == Chunk::Data {
                Some(DataFragment::parse(p.flags, p.payload)?)
            } else {
                None
            }
        } else {
            None
        };
        let ack = if let Some(p) = &control {
            if p.chunk == Chunk::Ack {
                if p.flags != 0 {
                    return Err(TakionError::InvalidPacket("ACK flags"));
                }
                let ack = DataAck::parse(p.payload)?;
                self.sender.validate_ack(&ack)?;
                Some(ack)
            } else {
                None
            }
        } else {
            None
        };
        if ty == 0 && fragment.is_none() && ack.is_none() {
            return Err(TakionError::InvalidPacket("运行期 chunk"));
        }
        let opened = self.security.open(bytes, payload)?;
        if let Some(fragment) = fragment {
            let messages = self.receiver.receive(fragment).map_err(|e| match e {
                TakionError::ReceiveWindow | TakionError::AmbiguousSequence => e,
                _ => TakionError::Rejected(format!("控制分片：{e}")),
            })?;
            for d in messages {
                self.emit(TransportEvent::Data(d))?;
            }
            self.ack_dirty = true;
        }
        if let Some(ack) = ack {
            for sequence in self.sender.acknowledge(&ack)? {
                self.emit(TransportEvent::Acknowledged(sequence))?;
            }
        }
        if let Some(header) = av {
            self.emit(TransportEvent::Av(AvPacket {
                received_at,
                payload: opened.bytes[header.payload_offset..].to_vec(),
                header,
                position: opened.position,
            }))?;
        }
        if let Some(c) = congestion {
            self.emit(TransportEvent::Congestion(c))?;
        }
        if matches!(ty, 1 | 6) {
            if bytes[3] != feedback_count_field(ty == 6, &opened.bytes[12..])? {
                return Err(TakionError::InvalidPacket("反馈包头数量与载荷不符"));
            }
            self.emit(TransportEvent::Feedback(FeedbackPacket {
                state: ty == 6,
                sequence: u16::from_be_bytes(bytes[1..3].try_into().unwrap()),
                position: opened.position,
                payload: opened.bytes[12..].to_vec(),
            }))?;
        }
        self.security.commit(&opened);
        Ok(())
    }
}
