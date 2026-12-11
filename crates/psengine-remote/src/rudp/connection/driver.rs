//! 有界接收、确认与原包重传，规格见 docs/protocol/rudp.md。
use super::*;
impl Connection {
    fn enqueue(&mut self, event: Event) -> Result<()> {
        if self.events.len() >= self.config.events
            || self.event_bytes + event.size() > self.config.event_bytes
        {
            return Err(RemoteError::Backpressure);
        }
        self.event_bytes += event.size();
        self.events.push_back(event);
        Ok(())
    }
    fn ack(&mut self, boundary: u16) -> Result<bool> {
        match self.sender.acknowledgment(boundary) {
            Ok(boundaries) => {
                for n in boundaries {
                    self.enqueue(Event::Acknowledged(n))?;
                }
                Ok(true)
            }
            Err(RemoteError::FutureAck | RemoteError::Ambiguous) => {
                self.stats.rejected += 1;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    pub(super) fn receive(
        &mut self,
        mut packet: Packet,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        if self.control_stream.is_some() && packet.prepare_control_segment().is_err() {
            self.stats.rejected += 1;
            return Ok(());
        }
        if packet.flags != 12 {
            return self.enqueue(Event::Unknown(packet));
        }
        match packet.kind {
            Kind::Ack => {
                self.ack(packet.acknowledgment().unwrap())?;
            }
            Kind::SwitchAck => {
                let boundary = packet.acknowledgment().unwrap();
                if self.ack(boundary)? && self.switch.is_some_and(|(n, _)| n == boundary) {
                    self.switch = None;
                    self.enqueue(Event::SwitchAcknowledged {
                        remote_next: packet.sequence().unwrap(),
                        local_next: boundary,
                    })?;
                }
            }
            kind if kind.data_offset().is_some() => {
                let result = self.receiver.receive(&packet, &self.config, Instant::now());
                match result {
                    Ok((events, duplicate)) => {
                        self.stats.duplicate += u64::from(duplicate);
                        if let Some(n) = packet.acknowledgment() {
                            self.ack(n)?;
                        }
                        for event in events {
                            self.enqueue(event)?;
                        }
                    }
                    Err(RemoteError::ReceiveWindow | RemoteError::Ambiguous) => {
                        self.stats.rejected += 1;
                    }
                    Err(e) => return Err(e),
                }
                self.acknowledge(deadline, token)?;
            }
            Kind::Finish => {
                if self.receiver.has_gap() {
                    return Err(RemoteError::Phase("FINISH前数据缺口"));
                }
                self.phase = Phase::Finished;
                self.sender = Sender::new(self.sender.next);
                self.enqueue(Event::Finished { bytes: packet.body })?;
            }
            Kind::InitResponse | Kind::CookieResponse => {
                self.stats.duplicate += 1;
            }
            _ => self.enqueue(Event::Unknown(packet))?,
        }
        Ok(())
    }
    fn pump_inner(&mut self, deadline: Instant, token: &CancellationToken) -> Result<()> {
        self.active(token)?;
        if self.phase != Phase::Open {
            return Ok(());
        }
        let now = Instant::now();
        // 持续 ctrl 的 0x0034 由控制层独立计时；原始 RUDP 调用保留投递等待期限。
        if self.control_stream.is_none() && self.switch.is_some_and(|(_, end)| now >= end) {
            return Err(RemoteError::Timeout("切换投递确认"));
        }
        if self.receiver.stalled(now, &self.config) {
            return Err(RemoteError::Timeout("接收缺口"));
        }
        let mut buffer = [0; 65536];
        let parse = if self.control_stream.is_some() {
            wire::parse_segments
        } else {
            wire::parse
        };
        for _ in 0..self.config.receive_packets.min(64) {
            self.active(token)?;
            if Instant::now() >= deadline {
                break;
            }
            match self.socket()?.recv(&mut buffer) {
                Ok(n) => match parse(&buffer[..n]) {
                    Ok(packets) => {
                        for packet in packets {
                            self.receive(packet, deadline, token)?;
                            if self.phase == Phase::Finished {
                                break;
                            }
                        }
                    }
                    Err(_) => self.stats.rejected += 1,
                },
                Err(e) if retryable(&e) => break,
                Err(e) => return Err(e.into()),
            }
            if self.phase == Phase::Finished {
                return Ok(());
            }
        }
        // 先处理ACK，再对仍在途的原包重传。
        for index in 0..self.sender.packets.len() {
            if Instant::now() >= deadline {
                break;
            }
            let pending = &self.sender.packets[index];
            if now.saturating_duration_since(pending.last) < self.config.resend {
                continue;
            }
            if pending.retries >= self.config.retries {
                return Err(RemoteError::Exhausted(pending.boundary));
            }
            let bytes = pending.bytes.clone();
            self.send_raw(&bytes, deadline, token)?;
            let pending = &mut self.sender.packets[index];
            pending.last = Instant::now();
            pending.retries += 1;
            self.stats.retransmitted += 1;
        }
        Ok(())
    }
    pub fn pump(&mut self, deadline: Instant, token: &CancellationToken) -> Result<()> {
        let result = self.pump_inner(deadline, token);
        if result.is_err() {
            self.close();
        }
        result
    }
}
