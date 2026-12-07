//! 有界可靠通道，依据 docs/protocol/takion.md。
mod receiver;
mod sender;
use crate::{Result, TakionError};
pub use receiver::*;
pub use sender::*;
use std::{cmp::Ordering, time::Duration};

pub fn sequence_order(a: u32, b: u32) -> Result<Ordering> {
    let d = a.wrapping_sub(b);
    match d {
        0 => Ok(Ordering::Equal),
        0x8000_0000 => Err(TakionError::AmbiguousSequence),
        1..=0x7fff_ffff => Ok(Ordering::Greater),
        _ => Ok(Ordering::Less),
    }
}
#[derive(Debug, Clone)]
pub struct ReliabilityConfig {
    pub pending_limit: usize,
    pub queued_packet_limit: usize,
    pub queued_byte_limit: usize,
    pub receive_packet_limit: usize,
    pub receive_byte_limit: usize,
    pub message_limit: usize,
    pub channel_limit: usize,
    pub retransmit_interval: Duration,
    pub retransmit_limit: u32,
}
impl Default for ReliabilityConfig {
    fn default() -> Self {
        Self {
            pending_limit: 16,
            queued_packet_limit: 256,
            queued_byte_limit: 256 * 1024,
            receive_packet_limit: 16,
            receive_byte_limit: crate::wire::RECEIVE_WINDOW as usize,
            message_limit: crate::MAX_MESSAGE,
            channel_limit: 32,
            retransmit_interval: Duration::from_millis(200),
            retransmit_limit: 25,
        }
    }
}
impl ReliabilityConfig {
    pub fn validate(&self) -> Result<()> {
        if !(1..=256).contains(&self.pending_limit)
            || !(1..=4096).contains(&self.queued_packet_limit)
            || self.queued_byte_limit == 0
            || self.queued_byte_limit > 4 * 1024 * 1024
            || !(1..=256).contains(&self.receive_packet_limit)
            || self.receive_byte_limit < self.message_limit
            || self.receive_byte_limit > 4 * 1024 * 1024
            || self.message_limit == 0
            || self.message_limit > crate::MAX_MESSAGE
            || !(1..=100).contains(&self.channel_limit)
            || self.retransmit_interval.is_zero()
            || self.retransmit_interval > Duration::from_secs(10)
            || self.retransmit_limit == 0
            || self.retransmit_limit > 100
        {
            return Err(TakionError::InvalidConfig("可靠通道上限"));
        }
        Ok(())
    }
}
