//! 类型化输入与反馈调度；依据 docs/protocol/feedback.md。
mod scheduler;
use crate::{Result, TakionError, TakionVersion};
pub use scheduler::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Touch {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InputState {
    pub buttons: u16,
    pub triggers: [u8; 2],
    pub sticks: [i16; 4],
    pub gyro: [f32; 3],
    pub accel: [f32; 3],
    pub orientation: [f32; 4],
    pub touches: [Option<Touch>; 2],
}
impl Default for InputState {
    fn default() -> Self {
        Self {
            buttons: 0,
            triggers: [0; 2],
            sticks: [0; 4],
            gyro: [0.; 3],
            accel: [0., 1., 0.],
            orientation: [0., 0., 0., 1.],
            touches: [None; 2],
        }
    }
}
impl InputState {
    pub fn decode(version: TakionVersion, b: &[u8]) -> Result<Self> {
        let len = match version {
            TakionVersion::Ps4 => 25,
            TakionVersion::Ps5 => 28,
            _ => return Err(TakionError::InvalidConfig("输入版本")),
        };
        if b.len() != len || b[0] != 0xa0 || (version == TakionVersion::Ps5 && b[25..] != [0, 0, 1])
        {
            return Err(TakionError::InvalidPacket("输入状态长度/标记"));
        }
        let mut state = Self::default();
        for i in 0..3 {
            let gyro = u16::from_le_bytes(b[1 + i * 2..3 + i * 2].try_into().unwrap());
            let accel = u16::from_le_bytes(b[7 + i * 2..9 + i * 2].try_into().unwrap());
            state.gyro[i] = gyro as f32 / 65535. * 60. - 30.;
            state.accel[i] = accel as f32 / 65535. * 10. - 5.;
        }
        let packed = u32::from_le_bytes(b[13..17].try_into().unwrap());
        if packed >> 30 != 0 {
            return Err(TakionError::InvalidPacket("压缩运动位"));
        }
        let largest = ((packed >> 1) & 3) as usize;
        let mut shift = 3;
        let mut sum = 0.;
        let range = std::f32::consts::FRAC_1_SQRT_2;
        for i in 0..4 {
            if i != largest {
                let v = ((packed >> shift) & 511) as f32 / 511. * (2. * range) - range;
                state.orientation[i] = v;
                sum += v * v;
                shift += 9;
            }
        }
        state.orientation[largest] =
            (1. - sum).max(0.).sqrt() * if packed & 1 != 0 { -1. } else { 1. };
        for i in 0..4 {
            state.sticks[i] = i16::from_be_bytes(b[17 + i * 2..19 + i * 2].try_into().unwrap());
        }
        Ok(state)
    }
    pub fn validate(&self) -> Result<()> {
        if self
            .gyro
            .iter()
            .chain(&self.accel)
            .chain(&self.orientation)
            .any(|v| !v.is_finite())
            || self
                .touches
                .iter()
                .flatten()
                .any(|t| t.id > 127 || t.x > 1920 || t.y > 942)
            || matches!(self.touches,[Some(a),Some(b)] if a.id==b.id)
        {
            return Err(TakionError::InvalidConfig("输入状态"));
        }
        Ok(())
    }
    pub fn encode(&self, version: TakionVersion) -> Result<Vec<u8>> {
        self.validate()?;
        if version == TakionVersion::Probe {
            return Err(TakionError::InvalidConfig("输入版本"));
        }
        let mut b = vec![0xa0];
        for &v in &self.gyro {
            b.extend(quantize(v, -30., 30.).to_le_bytes());
        }
        for &v in &self.accel {
            b.extend(quantize(v, -5., 5.).to_le_bytes());
        }
        let mut largest = 0;
        for i in 1..4 {
            if self.orientation[i].abs() > self.orientation[largest].abs() {
                largest = i;
            }
        }
        let mut packed = (largest as u32) << 1 | u32::from(self.orientation[largest] < 0.);
        let range = std::f64::consts::FRAC_1_SQRT_2;
        let mut shift = 3;
        for (i, &v) in self.orientation.iter().enumerate() {
            if i != largest {
                let value = (((v as f64).clamp(-range, range) + range) / (2. * range) * 511.)
                    .floor() as u32;
                packed |= value << shift;
                shift += 9;
            }
        }
        b.extend(packed.to_le_bytes());
        for v in self.sticks {
            b.extend(v.to_be_bytes());
        }
        if version == TakionVersion::Ps5 {
            b.extend([0, 0, 1]);
        }
        Ok(b)
    }
}
fn quantize(v: f32, min: f32, max: f32) -> u16 {
    (((v.clamp(min, max) - min) / (max - min)) * 65535.).floor() as u16
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEvent {
    Button { index: u8, value: u8 },
    Touch { down: bool, touch: Touch },
}
impl HistoryEvent {
    pub fn encode(&self) -> Result<Vec<u8>> {
        match *self {
            Self::Button { index, value } => {
                const CODES: [u8; 18] = [
                    0x88, 0x89, 0x8a, 0x8b, 0x82, 0x83, 0x80, 0x81, 0x84, 0x85, 0x8f, 0x90, 0x8c,
                    0x8d, 0x91, 0x8e, 0x86, 0x87,
                ];
                let code = *CODES
                    .get(index as usize)
                    .ok_or(TakionError::InvalidConfig("按钮索引"))?;
                Ok(if (10..16).contains(&index) {
                    vec![0x80, code | if value != 0 { 0x20 } else { 0 }]
                } else {
                    vec![0x80, code, value]
                })
            }
            Self::Touch { down, touch: t } => {
                if t.id > 127 || t.x > 1920 || t.y > 942 {
                    return Err(TakionError::InvalidConfig("触点"));
                }
                Ok(vec![
                    if down { 0xd0 } else { 0xc0 },
                    t.id,
                    (t.x >> 4) as u8,
                    ((t.x & 15) << 4 | t.y >> 8) as u8,
                    t.y as u8,
                ])
            }
        }
    }
    pub fn decode_all(bytes: &[u8]) -> Result<Vec<Self>> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if out.len() >= 16 {
                return Err(TakionError::InvalidPacket("历史事件数量"));
            }
            let event = match bytes[i] {
                0x80 => {
                    let code = *bytes
                        .get(i + 1)
                        .ok_or(TakionError::InvalidPacket("按钮截断"))?;
                    let index = match code {
                        0x88 => 0,
                        0x89 => 1,
                        0x8a => 2,
                        0x8b => 3,
                        0x82 => 4,
                        0x83 => 5,
                        0x80 => 6,
                        0x81 => 7,
                        0x84 => 8,
                        0x85 => 9,
                        0x8f | 0xaf => 10,
                        0x90 | 0xb0 => 11,
                        0x8c | 0xac => 12,
                        0x8d | 0xad => 13,
                        0x91 | 0xb1 => 14,
                        0x8e | 0xae => 15,
                        0x86 => 16,
                        0x87 => 17,
                        _ => return Err(TakionError::InvalidPacket("按钮代码")),
                    };
                    let value = if (10..16).contains(&index) {
                        i += 2;
                        if code & 0x20 != 0 {
                            255
                        } else {
                            0
                        }
                    } else {
                        let v = *bytes
                            .get(i + 2)
                            .ok_or(TakionError::InvalidPacket("按钮截断"))?;
                        i += 3;
                        v
                    };
                    Self::Button { index, value }
                }
                0xc0 | 0xd0 => {
                    let b = bytes
                        .get(i..i + 5)
                        .ok_or(TakionError::InvalidPacket("触点截断"))?;
                    let t = Touch {
                        id: b[1],
                        x: (b[2] as u16) << 4 | (b[3] >> 4) as u16,
                        y: ((b[3] & 15) as u16) << 8 | b[4] as u16,
                    };
                    let down = b[0] == 0xd0;
                    i += 5;
                    let e = Self::Touch { down, touch: t };
                    e.encode()?;
                    e
                }
                _ => return Err(TakionError::InvalidPacket("历史类型")),
            };
            out.push(event);
        }
        Ok(out)
    }
}
pub fn transitions(old: &InputState, new: &InputState) -> Result<Vec<HistoryEvent>> {
    new.validate()?;
    let mut out = Vec::new();
    let buttons = |mask: u16, value| {
        (0..16).filter_map(move |index| {
            (mask & (1 << index) != 0).then_some(HistoryEvent::Button { index, value })
        })
    };
    // 松开点击后再抬指，落指后再按下点击。
    out.extend(buttons(old.buttons & !new.buttons, 0));
    for i in 0..2 {
        let a = old.touches[i];
        let b = new.touches[i];
        if a == b {
            continue;
        }
        if let Some(t) = a {
            if b.is_none_or(|n| n.id != t.id) {
                out.push(HistoryEvent::Touch {
                    down: false,
                    touch: t,
                });
            }
        }
        if let Some(t) = b {
            out.push(HistoryEvent::Touch {
                down: true,
                touch: t,
            });
        }
    }
    out.extend(buttons(new.buttons & !old.buttons, 255));
    for i in 0..2 {
        if old.triggers[i] != new.triggers[i] {
            out.push(HistoryEvent::Button {
                index: 16 + i as u8,
                value: new.triggers[i],
            });
        }
    }
    Ok(out)
}
