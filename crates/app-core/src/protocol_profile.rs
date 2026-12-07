//! 主机协议分档的共享类型，见 docs/protocol/host-preparation.md。
use crate::HostPlatform;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RemotePlayProtocolProfile {
    Ps4V8,
    Ps4V9,
    Ps4V10,
    Ps5V1,
}

impl RemotePlayProtocolProfile {
    pub fn platform(self) -> HostPlatform {
        match self {
            Self::Ps5V1 => HostPlatform::Ps5,
            _ => HostPlatform::Ps4,
        }
    }
    pub fn request_path(self) -> &'static str {
        match self {
            Self::Ps4V8 | Self::Ps4V9 => "/sce/rp/regist",
            Self::Ps4V10 => "/sie/ps4/rp/sess/rgst",
            Self::Ps5V1 => "/sie/ps5/rp/sess/rgst",
        }
    }
    pub fn rp_version(self) -> Option<&'static str> {
        match self {
            Self::Ps4V8 => None,
            Self::Ps4V9 => Some("9.0"),
            Self::Ps4V10 => Some("10.0"),
            Self::Ps5V1 => Some("1.0"),
        }
    }
    pub fn accepts_online_id(self) -> bool {
        matches!(self, Self::Ps4V8 | Self::Ps4V9)
    }
    pub fn from_system_version(platform: &HostPlatform, value: &str) -> Option<Self> {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let version = value.parse::<u64>().ok()?;
        match platform {
            HostPlatform::Ps5 if version >= 8050001 => Some(Self::Ps5V1),
            HostPlatform::Ps4 if version >= 8000000 => Some(Self::Ps4V10),
            HostPlatform::Ps4 if version >= 7000000 => Some(Self::Ps4V9),
            HostPlatform::Ps4 if version > 0 => Some(Self::Ps4V8),
            _ => None,
        }
    }
}
