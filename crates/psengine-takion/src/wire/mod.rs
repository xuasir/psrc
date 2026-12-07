//! 报文字段与长度边界，依据 docs/protocol/takion.md。
mod control;
mod media;
use crate::{Result, TakionError};
pub use control::*;
pub use media::*;

pub(crate) fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(bytes[offset..offset + 2].try_into().unwrap())
}
pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
pub(crate) fn invalid(reason: &'static str) -> TakionError {
    TakionError::InvalidPacket(reason)
}
pub fn packet_type(bytes: &[u8]) -> Result<u8> {
    bytes
        .first()
        .map(|v| v & 15)
        .ok_or_else(|| invalid("空 UDP 包"))
}
