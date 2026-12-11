//! 累计ACK、有界乱序与原包重传；依据 rudp.md。
use super::*;
use crate::distance;
use std::{
    collections::{BTreeMap, VecDeque},
    time::Instant,
};
use zeroize::Zeroizing;
pub(super) struct Pending {
    pub boundary: u16,
    pub bytes: Zeroizing<Vec<u8>>,
    pub last: Instant,
    pub retries: u8,
}
pub(super) struct Sender {
    pub next: u16,
    pub acknowledged: u16,
    pub packets: VecDeque<Pending>,
    pub bytes: usize,
}
impl Sender {
    pub fn new(sequence: u16) -> Self {
        Self {
            next: sequence,
            acknowledged: sequence,
            packets: VecDeque::new(),
            bytes: 0,
        }
    }
    pub fn acknowledgment(&mut self, boundary: u16) -> Result<Vec<u16>> {
        if distance(boundary, self.next)? > 0 {
            return Err(RemoteError::FutureAck);
        }
        if distance(boundary, self.acknowledged)? <= 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        while self
            .packets
            .front()
            .is_some_and(|p| distance(p.boundary, boundary).is_ok_and(|d| d <= 0))
        {
            let p = self.packets.pop_front().unwrap();
            self.bytes -= p.bytes.len();
            out.push(p.boundary);
        }
        self.acknowledged = boundary;
        Ok(out)
    }
    pub fn push(&mut self, bytes: Vec<u8>, config: &Config, now: Instant) -> Result<u16> {
        if self.packets.len() >= config.send_packets || self.bytes + bytes.len() > config.send_bytes
        {
            return Err(RemoteError::Backpressure);
        }
        let sequence = self.next;
        self.next = self.next.wrapping_add(1);
        self.bytes += bytes.len();
        self.packets.push_back(Pending {
            boundary: self.next,
            bytes: Zeroizing::new(bytes),
            last: now,
            retries: 0,
        });
        Ok(sequence)
    }
    pub fn consume_unreliable_sequence(&mut self) {
        self.next = self.next.wrapping_add(1);
        if self.packets.is_empty() {
            self.acknowledged = self.next;
        }
    }
}
pub(super) struct Receiver {
    pub next: Option<u16>,
    queue: BTreeMap<u16, (wire::Kind, Zeroizing<Vec<u8>>)>,
    bytes: usize,
    gap: Option<Instant>,
    recent: VecDeque<(u16, wire::Kind, Zeroizing<Vec<u8>>)>,
    recent_bytes: usize,
}
impl Receiver {
    pub fn new(next: Option<u16>) -> Self {
        Self {
            next,
            queue: BTreeMap::new(),
            bytes: 0,
            gap: None,
            recent: VecDeque::new(),
            recent_bytes: 0,
        }
    }
    pub fn receive(
        &mut self,
        p: &wire::Packet,
        config: &Config,
        now: Instant,
    ) -> Result<(Vec<Event>, bool)> {
        let sequence = p.sequence().ok_or(RemoteError::Invalid("数据序号"))?;
        let bytes = p.data().ok_or(RemoteError::Invalid("数据类型"))?;
        let next = *self.next.get_or_insert(sequence);
        let delta = distance(sequence, next)?;
        if delta < 0 {
            if let Some((_, _, old)) = self.recent.iter().find(|(s, _, _)| *s == sequence) {
                // 同一序号重传可能更换是否捎带 ACK 的数据段类型，只校验承载数据一致。
                if old.as_slice() != bytes {
                    return Err(RemoteError::Phase("重复数据冲突"));
                }
            }
            return Ok((Vec::new(), true));
        }
        if delta as usize >= config.receive_packets {
            return Err(RemoteError::ReceiveWindow);
        }
        if let Some((_, old)) = self.queue.get(&sequence) {
            if old.as_slice() != bytes {
                return Err(RemoteError::Phase("重复数据冲突"));
            }
            return Ok((Vec::new(), true));
        }
        if self.bytes + bytes.len() > config.receive_bytes {
            return Err(RemoteError::ReceiveWindow);
        }
        self.bytes += bytes.len();
        self.queue
            .insert(sequence, (p.kind, Zeroizing::new(bytes.to_vec())));
        let mut out = Vec::new();
        let mut next = next;
        while let Some((kind, bytes)) = self.queue.remove(&next) {
            self.bytes -= bytes.len();
            self.recent_bytes += bytes.len();
            self.recent.push_back((next, kind, bytes.clone()));
            while self.recent.len() > config.receive_packets
                || self.recent_bytes > config.receive_bytes
            {
                self.recent_bytes -= self.recent.pop_front().unwrap().2.len();
            }
            out.push(Event::Data {
                sequence: next,
                kind,
                bytes: bytes.to_vec(),
            });
            next = next.wrapping_add(1);
        }
        // 释放连续数据后，剩余缺口属于新的等待区间。
        if next != self.next.unwrap_or(next) {
            self.gap = None;
        }
        self.next = Some(next);
        if self.queue.is_empty() {
            self.gap = None;
        } else {
            self.gap.get_or_insert(now);
        }
        Ok((out, false))
    }
    pub fn has_gap(&self) -> bool {
        !self.queue.is_empty()
    }
    pub fn stalled(&self, now: Instant, config: &Config) -> bool {
        self.gap
            .is_some_and(|t| now.saturating_duration_since(t) >= config.gap_timeout)
    }
}
