//! 40 字节 Opus 与两个历史副本，依据 audio.md。
use crate::{Result, TakionError, TakionVersion};
#[derive(Debug, Clone)]
pub struct MicrophonePacket {
    pub index: u16,
    pub payload: [u8; 120],
}
#[derive(Default)]
pub struct MicrophoneSender {
    history: Vec<[u8; 40]>,
    index: u16,
}
impl MicrophoneSender {
    pub fn prepare(&mut self, unit: [u8; 40]) -> Option<MicrophonePacket> {
        self.prepare_encoded(&unit)
    }
    /// 参考编码入口跳过短静音及其他尺寸，保持历史与序号。
    pub fn prepare_encoded(&mut self, unit: &[u8]) -> Option<MicrophonePacket> {
        let unit: [u8; 40] = unit.try_into().ok()?;
        if self.history.len() < 2 {
            self.history.push(unit);
            return None;
        }
        let mut payload = [0; 120];
        payload[..40].copy_from_slice(&unit);
        payload[40..80].copy_from_slice(&self.history[0]);
        payload[80..].copy_from_slice(&self.history[1]);
        Some(MicrophonePacket {
            index: self.index,
            payload,
        })
    }
    pub fn commit(&mut self, p: &MicrophonePacket) -> Result<()> {
        if p.index != self.index
            || self.history.len() != 2
            || p.payload[40..80] != self.history[0]
            || p.payload[80..] != self.history[1]
        {
            return Err(TakionError::InvalidPhase("麦克风快照"));
        }
        self.history[0] = self.history[1];
        self.history[1] = p.payload[..40].try_into().unwrap();
        self.index = self.index.wrapping_add(1);
        Ok(())
    }
    pub fn reset(&mut self) {
        self.history.clear();
        self.index = 0;
    }
}
impl MicrophonePacket {
    pub fn encode(&self, version: TakionVersion, position: u64) -> Result<Vec<u8>> {
        let offset = match version {
            TakionVersion::Ps4 => 19,
            TakionVersion::Ps5 => 20,
            _ => return Err(TakionError::InvalidConfig("麦克风版本")),
        };
        let mut b = vec![0; offset];
        b[0] = 3;
        b[1..3].copy_from_slice(&self.index.to_be_bytes());
        b[3..5].copy_from_slice(&self.index.wrapping_add(1).to_be_bytes());
        b[5..9].copy_from_slice(&0x00022821u32.to_be_bytes());
        b[9] = 5;
        b[14..18].copy_from_slice(&(position as u32).to_be_bytes());
        b.extend(self.payload);
        Ok(b)
    }
}
