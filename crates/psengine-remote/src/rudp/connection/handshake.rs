//! INIT/COOKIE有限握手，规格见 docs/protocol/rudp.md。
use super::*;
impl Connection {
    pub fn handshake(
        &mut self,
        seed: HandshakeSeed,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let result = self.handshake_inner(seed, deadline, token);
        if result.is_err() {
            self.close();
        }
        result
    }
    fn handshake_inner(
        &mut self,
        seed: HandshakeSeed,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        self.active(token)?;
        if self.phase != Phase::New {
            return Err(RemoteError::Phase("握手需要新连接"));
        }
        self.sender = Sender::new(seed.sequence);
        self.header = seed.header;
        let response = self.exchange(Kind::Init, &[], Kind::InitResponse, deadline, token)?;
        let cookie = &response
            .iter()
            .find(|p| p.flags == 12 && p.kind == Kind::InitResponse)
            .unwrap()
            .body[8..];
        let response =
            self.exchange(Kind::Cookie, cookie, Kind::CookieResponse, deadline, token)?;
        let index = response
            .iter()
            .position(|p| p.flags == 12 && p.kind == Kind::CookieResponse)
            .unwrap();
        self.receiver = Receiver::new(Some(response[index].sequence().unwrap().wrapping_add(1)));
        self.phase = Phase::Open;
        for packet in response.into_iter().skip(index + 1) {
            self.receive(packet, deadline, token)?;
        }
        Ok(())
    }
    fn exchange(
        &mut self,
        kind: Kind,
        cookie: &[u8],
        expected: Kind,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Vec<Packet>> {
        let mut buffer = [0; 65536];
        for _ in 0..self.config.handshake_attempts {
            let bytes =
                wire::encode(&[Packet::init(kind, self.sender.next, self.header, cookie)?])?;
            if bytes.len() > self.config.datagram {
                return Err(RemoteError::Invalid("握手cookie超限"));
            }
            self.send_raw(&bytes, deadline, token)?;
            self.sender.consume_unreliable_sequence();
            let phase_end = deadline.min(Instant::now() + self.config.handshake_wait);
            while Instant::now() < phase_end {
                self.remaining(deadline, token)?;
                match self.socket()?.recv(&mut buffer) {
                    Ok(n) => match wire::parse(&buffer[..n]) {
                        Ok(packets)
                            if packets.iter().any(|p| p.flags == 12 && p.kind == expected) =>
                        {
                            return Ok(packets)
                        }
                        _ => self.stats.rejected += 1,
                    },
                    Err(e) if retryable(&e) => {
                        token.wait_cancelled(
                            self.config
                                .io_poll
                                .min(phase_end.saturating_duration_since(Instant::now())),
                        );
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Err(RemoteError::Timeout("INIT/COOKIE回应"))
    }
}
