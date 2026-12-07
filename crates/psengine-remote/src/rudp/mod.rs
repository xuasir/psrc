//! 单 socket RUDP 控制承载与运行配置，依据 docs/protocol/rudp.md。
mod connection;
mod reliable;
mod stream;
#[cfg(test)]
mod tests;
pub mod wire;
use crate::{RemoteError, Result};
pub use connection::*;
use std::time::Duration;
pub use stream::RudpStream;
#[derive(Debug, Clone)]
pub struct Config {
    pub handshake_wait: Duration,
    pub handshake_attempts: u8,
    pub io_poll: Duration,
    pub resend: Duration,
    pub retries: u8,
    pub gap_timeout: Duration,
    pub send_packets: usize,
    pub send_bytes: usize,
    pub receive_packets: usize,
    pub receive_bytes: usize,
    pub events: usize,
    pub event_bytes: usize,
    pub datagram: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            handshake_wait: Duration::from_secs(1),
            handshake_attempts: 3,
            io_poll: Duration::from_millis(5),
            resend: Duration::from_millis(400),
            retries: 25,
            gap_timeout: Duration::from_secs(3),
            send_packets: 16,
            send_bytes: 65536,
            receive_packets: 16,
            receive_bytes: 65536,
            events: 64,
            event_bytes: 65536,
            datagram: 1400,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.handshake_wait.is_zero()
            || self.handshake_wait > Duration::from_secs(10)
            || !(1..=10).contains(&self.handshake_attempts)
            || self.io_poll.is_zero()
            || self.io_poll > Duration::from_millis(100)
            || self.resend.is_zero()
            || self.resend > Duration::from_secs(5)
            || self.retries > 25
            || self.gap_timeout.is_zero()
            || self.gap_timeout > Duration::from_secs(30)
            || !(1..=128).contains(&self.send_packets)
            || !(1..=128).contains(&self.receive_packets)
            || !(1..=512).contains(&self.events)
            || !(128..=wire::MAX_SEGMENT).contains(&self.datagram)
            || !(self.datagram..=1024 * 1024).contains(&self.send_bytes)
            || !(self.datagram..=1024 * 1024).contains(&self.receive_bytes)
            || !(self.datagram..=1024 * 1024).contains(&self.event_bytes)
        {
            return Err(RemoteError::Config("RUDP 预算/截止时间"));
        }
        Ok(())
    }
}
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    Data {
        sequence: u16,
        kind: wire::Kind,
        bytes: Vec<u8>,
    },
    Acknowledged(u16),
    SwitchAcknowledged {
        remote_next: u16,
        local_next: u16,
    },
    Unknown(wire::Packet),
    Finished {
        bytes: Vec<u8>,
    },
}
impl Event {
    pub(super) fn size(&self) -> usize {
        match self {
            Self::Data { bytes, .. } | Self::Finished { bytes } => bytes.len(),
            Self::Unknown(p) => p.body.len(),
            _ => 0,
        }
    }
}
impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Data {
                sequence,
                kind,
                bytes,
            } => f
                .debug_struct("RudpData")
                .field("sequence", sequence)
                .field("kind", kind)
                .field("size", &bytes.len())
                .finish(),
            Self::Acknowledged(n) => f.debug_tuple("Acknowledged").field(n).finish(),
            Self::SwitchAcknowledged {
                remote_next,
                local_next,
            } => f
                .debug_struct("SwitchAcknowledged")
                .field("remote_next", remote_next)
                .field("local_next", local_next)
                .finish(),
            Self::Unknown(p) => p.fmt(f),
            Self::Finished { bytes } => f
                .debug_struct("Finished")
                .field("size", &bytes.len())
                .finish(),
        }
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub rejected: u64,
    pub retransmitted: u64,
    pub duplicate: u64,
}
