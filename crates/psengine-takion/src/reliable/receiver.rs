//! 乱序存储、累计/gap ACK 与通道分片组装，依据 docs/protocol/takion.md。
use super::{sequence_order, ReliabilityConfig};
use crate::{
    wire::{ControlData, DataAck, DataFragment, Gap},
    Result, TakionError,
};
use std::{cmp::Ordering, collections::HashMap};
struct Assembly {
    kind: u8,
    first: u32,
    payload: Vec<u8>,
}
pub struct ReliableReceiver {
    config: ReliabilityConfig,
    next: u32,
    buffer: HashMap<u32, DataFragment>,
    assemblies: HashMap<u16, Assembly>,
    bytes: usize,
    duplicates: Vec<u32>,
}
impl ReliableReceiver {
    pub fn new(initial: u32, config: ReliabilityConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            config,
            next: initial,
            buffer: HashMap::new(),
            assemblies: HashMap::new(),
            bytes: 0,
            duplicates: Vec::new(),
        })
    }
    pub fn receive(&mut self, fragment: DataFragment) -> Result<Vec<ControlData>> {
        let order = sequence_order(fragment.sequence, self.next)?;
        if order == Ordering::Less || self.buffer.contains_key(&fragment.sequence) {
            if self.duplicates.len() < 16 {
                self.duplicates.push(fragment.sequence);
            }
            return Ok(Vec::new());
        }
        if fragment.sequence.wrapping_sub(self.next) >= self.config.receive_packet_limit as u32
            || self.buffer.len() >= self.config.receive_packet_limit
            || self.bytes + fragment.body.len() > self.config.receive_byte_limit
        {
            return Err(TakionError::ReceiveWindow);
        }
        if fragment.channel >= 100 {
            return Err(TakionError::InvalidPacket("DATA 通道"));
        }
        self.validate_contiguous(&fragment)?;
        self.bytes += fragment.body.len();
        self.buffer.insert(fragment.sequence, fragment);
        let mut output = Vec::new();
        while let Some(fragment) = self.buffer.remove(&self.next) {
            self.bytes -= fragment.body.len();
            if let Some(mut a) = self.assemblies.remove(&fragment.channel) {
                self.bytes -= a.payload.len();
                a.payload.extend(fragment.body);
                if fragment.last {
                    output.push(ControlData {
                        channel: fragment.channel,
                        kind: a.kind,
                        first_sequence: a.first,
                        last_sequence: fragment.sequence,
                        payload: a.payload,
                    });
                } else {
                    self.bytes += a.payload.len();
                    self.assemblies.insert(fragment.channel, a);
                }
            } else {
                let (&kind, payload) = fragment.body.split_first().expect("连续消费已验证首片类型");
                if fragment.last {
                    output.push(ControlData {
                        channel: fragment.channel,
                        kind,
                        first_sequence: fragment.sequence,
                        last_sequence: fragment.sequence,
                        payload: payload.to_vec(),
                    });
                } else {
                    self.bytes += payload.len();
                    self.assemblies.insert(
                        fragment.channel,
                        Assembly {
                            kind,
                            first: fragment.sequence,
                            payload: payload.to_vec(),
                        },
                    );
                }
            }
            self.next = self.next.wrapping_add(1);
        }
        Ok(output)
    }
    /// 仅模拟长度和通道，避免错误批次丢失已有片段或复制媒体载荷。
    fn validate_contiguous(&self, incoming: &DataFragment) -> Result<()> {
        let mut sizes: HashMap<_, _> = self
            .assemblies
            .iter()
            .map(|(&channel, a)| (channel, a.payload.len()))
            .collect();
        let mut next = self.next;
        loop {
            let fragment = if next == incoming.sequence {
                incoming
            } else if let Some(fragment) = self.buffer.get(&next) {
                fragment
            } else {
                break;
            };
            let size = if let Some(size) = sizes.remove(&fragment.channel) {
                size + fragment.body.len()
            } else {
                let (_, payload) = fragment
                    .body
                    .split_first()
                    .ok_or(TakionError::InvalidPacket("DATA 首片缺少类型"))?;
                if !fragment.last && sizes.len() >= self.config.channel_limit {
                    return Err(TakionError::InvalidPacket("活跃分片通道超限"));
                }
                payload.len()
            };
            if size > self.config.message_limit {
                return Err(TakionError::InvalidPacket("消息超限"));
            }
            if !fragment.last {
                sizes.insert(fragment.channel, size);
            }
            next = next.wrapping_add(1);
        }
        Ok(())
    }
    pub fn ack(&mut self) -> DataAck {
        let cumulative = self.next.wrapping_sub(1);
        let mut offsets: Vec<u16> = self
            .buffer
            .keys()
            .map(|s| s.wrapping_sub(cumulative) as u16)
            .collect();
        offsets.sort_unstable();
        let mut gaps: Vec<Gap> = Vec::new();
        for n in offsets {
            match gaps.last_mut() {
                Some(g) if g.end + 1 == n => g.end = n,
                _ => gaps.push(Gap { start: n, end: n }),
            }
        }
        DataAck {
            cumulative,
            window: (self.config.receive_byte_limit - self.bytes) as u32,
            gaps,
            duplicates: std::mem::take(&mut self.duplicates),
        }
    }
    pub fn retained_bytes(&self) -> usize {
        self.bytes
    }
}
