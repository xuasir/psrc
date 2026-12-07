//! 下行设备数据保留未知字段；依据 feedback.md。
use crate::{Result, TakionError};
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DeviceFeedback {
    Rumble {
        unknown: u8,
        left: u8,
        right: u8,
        tail: Vec<u8>,
    },
    Trigger {
        left_type: u8,
        right_type: u8,
        left: [u8; 10],
        right: [u8; 10],
        raw: Vec<u8>,
    },
    Pad(PadInfo),
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PadInfo {
    pub sequence: Option<u16>,
    pub timestamp: Option<u32>,
    pub player: u8,
    pub led: [u8; 3],
    pub motion_reset: bool,
    pub haptic_intensity: u8,
    pub trigger_intensity: u8,
    pub raw: Vec<u8>,
}
impl DeviceFeedback {
    pub fn parse(kind: u8, b: &[u8]) -> Result<Option<Self>> {
        Ok(Some(match kind {
            7 => {
                if b.len() < 3 {
                    return Err(TakionError::InvalidPacket("rumble 长度"));
                }
                Self::Rumble {
                    unknown: b[0],
                    left: b[1],
                    right: b[2],
                    tail: b[3..].to_vec(),
                }
            }
            11 => {
                if b.len() < 25 {
                    return Err(TakionError::InvalidPacket("trigger 长度"));
                }
                Self::Trigger {
                    left_type: b[1],
                    right_type: b[2],
                    left: b[5..15].try_into().unwrap(),
                    right: b[15..25].try_into().unwrap(),
                    raw: b.to_vec(),
                }
            }
            9 => {
                if b.len() != 17 && b.len() != 25 {
                    return Err(TakionError::InvalidPacket("pad info 长度"));
                }
                let o = if b.len() == 25 { 8 } else { 0 };
                Self::Pad(PadInfo {
                    sequence: (o == 8).then(|| u16::from_be_bytes(b[..2].try_into().unwrap())),
                    timestamp: (o == 8).then(|| u32::from_be_bytes(b[4..8].try_into().unwrap())),
                    player: b[o],
                    led: b[o + 1..o + 4].try_into().unwrap(),
                    motion_reset: b[o + 4] != 0,
                    haptic_intensity: b[o + 12],
                    trigger_intensity: b[o + 13],
                    raw: b.to_vec(),
                })
            }
            _ => return Ok(None),
        }))
    }
}
