//! 发送窗口、选择 ACK 与原包重传，依据 docs/protocol/takion.md。
use super::{sequence_order, ReliabilityConfig};
use crate::{
    wire::{ControlData, DataAck, DataFragment},
    Result, TakionError,
};
use std::{cmp::Ordering, collections::VecDeque, time::Duration};
struct Waiting {
    fragment: DataFragment,
    allocation_size: usize,
    wire: Option<Vec<u8>>,
}
struct Pending {
    sequence: u32,
    bytes: usize,
    wire: Vec<u8>,
    sent_at: Duration,
    retries: u32,
}
pub struct ReliableSender {
    config: ReliabilityConfig,
    next: u32,
    last_sent: Option<u32>,
    cumulative: u32,
    peer_window: usize,
    waiting: VecDeque<Waiting>,
    pending: VecDeque<Pending>,
    bytes: usize,
}
impl ReliableSender {
    pub fn new(initial: u32, window: u32, config: ReliabilityConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            config,
            next: initial,
            last_sent: None,
            cumulative: initial.wrapping_sub(1),
            peer_window: window as usize,
            waiting: VecDeque::new(),
            pending: VecDeque::new(),
            bytes: 0,
        })
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn queued_count(&self) -> usize {
        self.waiting.len()
    }
    pub fn idle(&self) -> bool {
        self.pending.is_empty() && self.waiting.is_empty()
    }
    pub fn enqueue(
        &mut self,
        channel: u16,
        kind: u8,
        payload: &[u8],
        datagram_limit: usize,
    ) -> Result<(u32, u32)> {
        if payload.len() > self.config.message_limit
            || channel >= 100
            || !(27..=crate::MAX_DATAGRAM).contains(&datagram_limit)
        {
            return Err(TakionError::InvalidConfig("消息/通道/MTU"));
        }
        let first_capacity = datagram_limit - 26;
        let continuation_capacity = datagram_limit - 25;
        let remaining = payload.len().saturating_sub(first_capacity);
        let count = 1 + remaining.div_ceil(continuation_capacity);
        let bytes = payload.len() + 1;
        if self.waiting.len() + self.pending.len() + count > self.config.queued_packet_limit
            || self.bytes + bytes > self.config.queued_byte_limit
        {
            return Err(TakionError::Backpressure);
        }
        let first = self.next;
        let mut offset = 0;
        for i in 0..count {
            let size = (payload.len() - offset).min(if i == 0 {
                first_capacity
            } else {
                continuation_capacity
            });
            let mut body = Vec::with_capacity(size + usize::from(i == 0));
            if i == 0 {
                body.push(kind);
            }
            body.extend_from_slice(&payload[offset..offset + size]);
            self.waiting.push_back(Waiting {
                fragment: DataFragment {
                    sequence: self.next,
                    channel,
                    last: i + 1 == count,
                    body,
                },
                allocation_size: size,
                wire: None,
            });
            self.next = self.next.wrapping_add(1);
            offset += size;
        }
        self.bytes += bytes;
        Ok((first, self.next.wrapping_sub(1)))
    }
    /// prepare 只执行一次，send 成功后才登记实际发送范围与时间。
    pub fn transmit(
        &mut self,
        now: Duration,
        mut prepare: impl FnMut(&DataFragment, usize) -> Result<Vec<u8>>,
        mut send: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut inflight: usize = self.pending.iter().map(|p| p.bytes).sum();
        while self.pending.len() < self.config.pending_limit {
            let Some(waiting) = self.waiting.front_mut() else {
                break;
            };
            if inflight + waiting.fragment.body.len() > self.peer_window {
                break;
            }
            if waiting.wire.is_none() {
                waiting.wire = Some(prepare(&waiting.fragment, waiting.allocation_size)?);
            }
            send(waiting.wire.as_ref().unwrap())?;
            let w = self.waiting.pop_front().unwrap();
            let bytes = w.fragment.body.len();
            inflight += bytes;
            self.last_sent = Some(w.fragment.sequence);
            self.pending.push_back(Pending {
                sequence: w.fragment.sequence,
                bytes,
                wire: w.wire.unwrap(),
                sent_at: now,
                retries: 0,
            });
        }
        Ok(())
    }
    pub fn validate_ack(&self, ack: &DataAck) -> Result<()> {
        ack.validate()?;
        let latest = self.last_sent.unwrap_or(self.cumulative);
        if sequence_order(ack.cumulative, latest)? == Ordering::Greater {
            return Err(TakionError::FutureAck);
        }
        for gap in &ack.gaps {
            if sequence_order(ack.cumulative.wrapping_add(gap.end as u32), latest)?
                == Ordering::Greater
            {
                return Err(TakionError::FutureAck);
            }
        }
        for d in &ack.duplicates {
            if sequence_order(*d, latest)? == Ordering::Greater {
                return Err(TakionError::FutureAck);
            }
        }
        Ok(())
    }
    pub fn acknowledge(&mut self, ack: &DataAck) -> Result<Vec<u32>> {
        self.validate_ack(ack)?;
        if sequence_order(ack.cumulative, self.cumulative)? == Ordering::Greater {
            self.cumulative = ack.cumulative;
        }
        self.peer_window = ack.window as usize;
        let mut delivered = Vec::new();
        let mut kept = VecDeque::new();
        while let Some(p) = self.pending.pop_front() {
            let cumulative = sequence_order(p.sequence, self.cumulative)? != Ordering::Greater;
            let delta = p.sequence.wrapping_sub(ack.cumulative);
            let selected = ack
                .gaps
                .iter()
                .any(|g| delta >= g.start as u32 && delta <= g.end as u32);
            if cumulative || selected {
                self.bytes -= p.bytes;
                delivered.push(p.sequence);
            } else {
                kept.push_back(p);
            }
        }
        self.pending = kept;
        Ok(delivered)
    }
    pub fn retransmit(
        &mut self,
        now: Duration,
        mut send: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        for p in &mut self.pending {
            if now.saturating_sub(p.sent_at) < self.config.retransmit_interval {
                continue;
            }
            if p.retries >= self.config.retransmit_limit {
                return Err(TakionError::RetransmissionExhausted(p.sequence));
            }
            send(&p.wire)?;
            p.retries += 1;
            p.sent_at = now;
        }
        Ok(())
    }
    pub fn deadline(&self) -> Option<Duration> {
        self.pending
            .iter()
            .map(|p| p.sent_at + self.config.retransmit_interval)
            .min()
    }
    pub fn is_pending(&self, sequence: u32) -> bool {
        self.pending.iter().any(|p| p.sequence == sequence)
            || self.waiting.iter().any(|w| w.fragment.sequence == sequence)
    }
}
impl From<ControlData> for (u16, u8, Vec<u8>) {
    fn from(d: ControlData) -> Self {
        (d.channel, d.kind, d.payload)
    }
}
