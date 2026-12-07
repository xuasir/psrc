//! DDP 报文编码；协议规格见 docs/protocol/discovery.md。

use crate::HostDiscoveryError;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryProtocol {
    Ps4,
    Ps5,
}

impl DiscoveryProtocol {
    pub const fn port(self) -> u16 {
        match self {
            Self::Ps4 => 987,
            Self::Ps5 => 9302,
        }
    }

    pub const fn version(self) -> &'static str {
        match self {
            Self::Ps4 => "00020020",
            Self::Ps5 => "00030010",
        }
    }

    pub fn from_version(version: &str) -> Option<Self> {
        match version {
            "00020020" => Some(Self::Ps4),
            "00030010" => Some(Self::Ps5),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WakeupCredential(u64);

impl WakeupCredential {
    pub const fn from_u64(value: u64) -> Self {
        Self(value)
    }

    pub fn from_registration_key(key: &str) -> Result<Self, HostDiscoveryError> {
        let key = key.trim();
        if key.is_empty()
            || key.len() > 32
            || key.len() % 2 != 0
            || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(HostDiscoveryError::InvalidCredential);
        }
        // 注册响应保存十六进制编码的 ASCII 文本；先解码字节，再解释文本数值。
        // 与 example 一致在首个 NUL 结束，文本最多八位，原注册产物保持原字节。
        let mut value = 0u64;
        let mut digits = 0;
        for pair in key.as_bytes().chunks_exact(2) {
            let byte = (char::from(pair[0]).to_digit(16).unwrap() * 16
                + char::from(pair[1]).to_digit(16).unwrap()) as u8;
            if byte == 0 {
                break;
            }
            let digit = char::from(byte)
                .to_digit(16)
                .ok_or(HostDiscoveryError::InvalidCredential)?;
            digits += 1;
            if digits > 8 {
                return Err(HostDiscoveryError::InvalidCredential);
            }
            value = (value << 4) | u64::from(digit);
        }
        if digits == 0 {
            return Err(HostDiscoveryError::InvalidCredential);
        }
        Ok(Self(value))
    }
}

impl fmt::Debug for WakeupCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("WakeupCredential([redacted])")
    }
}

pub fn encode_search_packet(protocol: DiscoveryProtocol) -> Vec<u8> {
    format!(
        "SRCH * HTTP/1.1\ndevice-discovery-protocol-version:{}\n\0",
        protocol.version()
    )
    .into_bytes()
}

pub fn encode_wakeup_packet(protocol: DiscoveryProtocol, credential: WakeupCredential) -> Vec<u8> {
    format!(
        "WAKEUP * HTTP/1.1\nclient-type:vr\nauth-type:R\nmodel:w\napp-type:r\nuser-credential:{}\ndevice-discovery-protocol-version:{}\n\0",
        credential.0, protocol.version()
    ).into_bytes()
}
