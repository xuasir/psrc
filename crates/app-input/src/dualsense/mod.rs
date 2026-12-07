//! DualSense 设备媒体；协议发送仍由现有原生 HID writer 持有。
pub(crate) mod audio;
pub mod stream;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MicrophoneSource {
    Auto,
    #[default]
    BuiltIn,
    Headset,
}
impl MicrophoneSource {
    pub fn bits(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::BuiltIn => 1,
            Self::Headset => 2,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub product: u16,
    pub firmware: u16,
    pub headphones: bool,
    pub headset_microphone: bool,
    pub charging: bool,
    pub edge_buttons: u8,
}

pub(crate) mod crc {
    pub const PREFIX_OUTPUT: u8 = 0xa2;
    pub fn seal(prefix: u8, report: &mut [u8]) {
        let n = report.len() - 4;
        let value = crate::hid::crc(prefix, &report[..n]);
        report[n..].copy_from_slice(&value.to_le_bytes());
    }
    #[cfg(test)]
    pub fn verify(prefix: u8, report: &[u8]) -> bool {
        report.len() >= 4
            && crate::hid::crc(prefix, &report[..report.len() - 4])
                == u32::from_le_bytes(report[report.len() - 4..].try_into().unwrap())
    }
}

/// 输入语音与按键共享报告 ID，类型及 CRC 同时验证后交给录音域。
pub fn microphone_packet(report: &[u8]) -> Option<(u8, [u8; 71])> {
    if report.len() != 78
        || report[0] != 0x31
        || report[1] & 15 != 2
        || crate::hid::crc(0xa1, &report[..74]) != u32::from_le_bytes(report[74..].try_into().ok()?)
    {
        return None;
    }
    Some((report[2], report[3..74].try_into().ok()?))
}
