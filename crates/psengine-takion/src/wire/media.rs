//! AV 与反馈字段，依据 docs/protocol/takion.md。
use super::{invalid, packet_type, u16_at, u32_at};
use crate::{Result, TakionVersion, MAX_DATAGRAM};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvHeader {
    pub video: bool,
    pub metadata: bool,
    pub nalu_metadata: Option<[u8; 3]>,
    pub packet_index: u16,
    pub frame_index: u16,
    pub unit: u16,
    pub total: u16,
    pub fec: u16,
    pub codec: u8,
    pub key_low: u32,
    pub video_word: u16,
    pub adaptive_index: u8,
    pub haptics: bool,
    /// PS5 原始音频通道类型；扩展通道按协商归属，供后续专用音效取证。
    pub audio_channel: u8,
    pub payload_offset: usize,
    pub audio_unit_size: u8,
    pub audio_source_count: u8,
    pub audio_fec_count: u8,
}
impl AvHeader {
    pub fn parse(v: TakionVersion, b: &[u8]) -> Result<Self> {
        let ty = packet_type(b)?;
        if b.len() < 18 || b.len() > MAX_DATAGRAM || !matches!(ty, 2 | 3) {
            return Err(invalid("AV 头"));
        }
        let video = ty == 2;
        let metadata = b[0] & 16 != 0;
        let modern = v != TakionVersion::Probe;
        let base = if video {
            21
        } else if !modern {
            18
        } else if v == TakionVersion::Ps5 {
            20
        } else {
            19
        };
        let offset = base + if metadata { 3 } else { 0 };
        let minimum = if !modern {
            offset
        } else if video {
            25.max(offset)
        } else {
            (base + 1).max(offset)
        };
        if b.len() < minimum {
            return Err(invalid("AV payload 偏移"));
        }
        let units = u32_at(b, 5);
        let (unit, total, fec) = if video || !modern {
            (
                ((units >> 21) & 0x7ff) as u16,
                (((units >> 10) & 0x7ff) + 1) as u16,
                (units & 0x3ff) as u16,
            )
        } else {
            (
                (units >> 24) as u16,
                (((units >> 16) & 255) + 1) as u16,
                (units & 0xffff) as u16,
            )
        };
        if unit >= total || (video && fec >= total) {
            return Err(invalid("AV unit 范围"));
        }
        Ok(Self {
            video,
            metadata,
            nalu_metadata: if metadata {
                let start = if !video && v == TakionVersion::Ps5 {
                    base - 1
                } else {
                    base
                };
                Some(b[start..start + 3].try_into().unwrap())
            } else {
                None
            },
            packet_index: u16_at(b, 1),
            frame_index: u16_at(b, 3),
            unit,
            total,
            fec,
            codec: b[9],
            key_low: u32_at(b, 14),
            video_word: if video { u16_at(b, 18) } else { 0 },
            adaptive_index: if video { b[20] >> 5 } else { 0 },
            haptics: !video && v == TakionVersion::Ps5 && b[offset - 1] == 2,
            audio_channel: if !video && v == TakionVersion::Ps5 {
                b[offset - 1]
            } else {
                0
            },
            payload_offset: offset,
            audio_unit_size: if !video && modern {
                (fec >> 8) as u8
            } else {
                0
            },
            audio_source_count: if !video && modern {
                (fec & 15) as u8
            } else {
                0
            },
            audio_fec_count: if !video && modern {
                ((fec >> 4) & 15) as u8
            } else {
                0
            },
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvPacket {
    pub received_at: std::time::Instant,
    pub header: AvHeader,
    pub position: u64,
    pub payload: Vec<u8>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Congestion {
    pub word: u16,
    pub received: u16,
    pub lost: u16,
}
impl Congestion {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() != 15 || packet_type(b)? != 5 {
            return Err(invalid("拥塞包长度"));
        }
        Ok(Self {
            word: u16_at(b, 1),
            received: u16_at(b, 3),
            lost: u16_at(b, 5),
        })
    }
    pub fn encode(self, position: u64) -> Vec<u8> {
        let mut b = vec![5];
        b.extend(self.word.to_be_bytes());
        b.extend(self.received.to_be_bytes());
        b.extend(self.lost.to_be_bytes());
        b.extend([0; 4]);
        b.extend((position as u32).to_be_bytes());
        b
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackPacket {
    pub state: bool,
    pub sequence: u16,
    pub position: u64,
    pub payload: Vec<u8>,
}
pub(crate) fn feedback_count_field(state: bool, payload: &[u8]) -> Result<u8> {
    if state {
        return Ok(0);
    }
    let events =
        crate::input::HistoryEvent::decode_all(payload).map_err(|_| invalid("输入历史事件格式"))?;
    u8::try_from(events.len())
        .ok()
        .and_then(|count| count.checked_sub(1))
        .ok_or(invalid("输入历史数量无效"))
}
pub fn feedback_packet(
    state: bool,
    sequence: u16,
    position: u64,
    payload: &[u8],
) -> Result<Vec<u8>> {
    if payload.len() > MAX_DATAGRAM - 12 {
        return Err(invalid("反馈载荷超限"));
    }
    let mut b = vec![if state { 6 } else { 1 }];
    b.extend(sequence.to_be_bytes());
    b.push(feedback_count_field(state, payload)?);
    b.extend((position as u32).to_be_bytes());
    b.extend([0; 4]);
    b.extend(payload);
    Ok(b)
}
/// v7 探测包位置固定为零，padding 采用确定性字节。
pub fn probe_packet(frame: u16, unit: u16, tag: u32, size: usize) -> Result<Vec<u8>> {
    if !(26..=MAX_DATAGRAM).contains(&size) || unit >= 2048 {
        return Err(invalid("探测包尺寸"));
    }
    let mut b = vec![0; size];
    b[0] = 3;
    b[1..3].copy_from_slice(&unit.to_be_bytes());
    b[3..5].copy_from_slice(&frame.to_be_bytes());
    b[5..9].copy_from_slice(&(((unit as u32) << 21) | (2047 << 10)).to_be_bytes());
    b[9] = 255;
    b[22..26].copy_from_slice(&tag.to_be_bytes());
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::HistoryEvent;

    #[test]
    fn feedback_count_field_rejects_empty_and_over_u8_history() {
        assert!(feedback_count_field(false, &[]).is_err());
        let event = HistoryEvent::Button {
            index: 0,
            value: 255,
        }
        .encode()
        .unwrap();
        let mut payload = Vec::new();
        for _ in 0..256 {
            payload.extend_from_slice(&event);
        }
        assert!(feedback_count_field(false, &payload).is_err());
    }
}
