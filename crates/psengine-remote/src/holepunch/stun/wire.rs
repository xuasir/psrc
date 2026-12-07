//! RFC 8489有界属性编解码，规格见 docs/protocol/holepunch.md。
use crate::{RemoteError, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
pub const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
pub const MAX_RESPONSE: usize = 2048;
pub fn binding_request(transaction: [u8; 12]) -> [u8; 20] {
    let mut bytes = [0; 20];
    bytes[1] = 1;
    bytes[4..8].copy_from_slice(&COOKIE);
    bytes[8..].copy_from_slice(&transaction);
    bytes
}
pub fn binding_response(bytes: &[u8], transaction: [u8; 12]) -> Result<SocketAddr> {
    if bytes.len() < 20
        || bytes.len() > MAX_RESPONSE
        || bytes[..2] != [1, 1]
        || bytes.len() != 20 + u16::from_be_bytes([bytes[2], bytes[3]]) as usize
        || bytes.len() % 4 != 0
        || bytes[4..8] != COOKIE
        || bytes[8..20] != transaction
    {
        return Err(RemoteError::Invalid("STUN头/事务"));
    }
    let mut plain = None;
    let mut xored = None;
    let mut cursor = 20;
    while cursor < bytes.len() {
        if cursor + 4 > bytes.len() {
            return Err(RemoteError::Invalid("STUN属性头"));
        }
        let kind = u16::from_be_bytes([bytes[cursor], bytes[cursor + 1]]);
        let size = u16::from_be_bytes([bytes[cursor + 2], bytes[cursor + 3]]) as usize;
        let end = cursor + 4 + size;
        let padded = cursor + 4 + ((size + 3) & !3);
        if padded > bytes.len() {
            return Err(RemoteError::Invalid("STUN属性长度"));
        }
        if kind == 1 || kind == 0x20 {
            let value = address(&bytes[cursor + 4..end], kind == 0x20, transaction)?;
            let target = if kind == 1 { &mut plain } else { &mut xored };
            if target.is_some_and(|old| old != value) {
                return Err(RemoteError::Invalid("STUN映射冲突"));
            }
            *target = Some(value);
        }
        cursor = padded;
    }
    xored.or(plain).ok_or(RemoteError::Invalid("STUN缺少映射"))
}
fn address(value: &[u8], xored: bool, transaction: [u8; 12]) -> Result<SocketAddr> {
    if value.len() < 4 || value[0] != 0 {
        return Err(RemoteError::Invalid("STUN地址属性"));
    }
    let family = value[1];
    if !matches!((family, value.len()), (1, 8) | (2, 20)) {
        return Err(RemoteError::Invalid("STUN地址族/长度"));
    }
    let mut mask = [0; 16];
    mask[..4].copy_from_slice(&COOKIE);
    mask[4..].copy_from_slice(&transaction);
    let port = u16::from_be_bytes([value[2], value[3]]) ^ if xored { 0x2112 } else { 0 };
    let mut ip = [0; 16];
    for i in 0..value.len() - 4 {
        ip[i] = value[i + 4] ^ if xored { mask[i] } else { 0 };
    }
    let ip = if family == 1 {
        IpAddr::V4(Ipv4Addr::new(ip[0], ip[1], ip[2], ip[3]))
    } else {
        IpAddr::V6(Ipv6Addr::from(ip))
    };
    let address = SocketAddr::new(ip, port);
    if !super::super::usable(address) {
        return Err(RemoteError::Invalid("STUN映射地址"));
    }
    Ok(address)
}
