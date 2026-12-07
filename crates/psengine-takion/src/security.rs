//! GMAC 归一化与验证后位置提交，依据 docs/protocol/takion.md、gkcrypt.md。
use crate::{wire::packet_type, Result, TakionError};
use psengine_crypto::{MediaCipher, MediaKeyPosition, VerifiedMediaPosition};
use std::ops::Range;

pub struct PacketSecurity {
    send: Option<MediaCipher>,
    receive: Option<MediaCipher>,
    receive_position: MediaKeyPosition,
    next_send: u64,
}
impl Default for PacketSecurity {
    fn default() -> Self {
        Self {
            send: None,
            receive: None,
            receive_position: MediaKeyPosition::default(),
            next_send: 0,
        }
    }
}
pub struct OpenedPacket {
    pub bytes: Vec<u8>,
    pub position: u64,
    verified: Option<VerifiedMediaPosition>,
}
impl PacketSecurity {
    pub fn enabled(&self) -> bool {
        self.send.is_some()
    }
    pub fn install(&mut self, send: MediaCipher, receive: MediaCipher) -> Result<()> {
        if self.enabled() {
            return Err(TakionError::InvalidPhase("密钥已启用"));
        }
        self.send = Some(send);
        self.receive = Some(receive);
        Ok(())
    }
    pub fn receive_position(&self) -> u64 {
        self.receive_position.committed()
    }
    pub fn send_position(&self) -> u64 {
        self.next_send
    }
    pub fn reserve(&mut self, size: usize) -> Result<u64> {
        if !self.enabled() {
            return Ok(0);
        }
        let advance = (size as u64)
            .checked_add((size % 16) as u64)
            .ok_or(psengine_crypto::CryptoError::KeyPositionOverflow)?;
        let position = self.next_send;
        self.next_send = position
            .checked_add(advance)
            .ok_or(psengine_crypto::CryptoError::KeyPositionOverflow)?;
        Ok(position)
    }
    pub fn seal(
        &self,
        bytes: &mut [u8],
        position: u64,
        payload: Option<Range<usize>>,
    ) -> Result<()> {
        let layout = layout(bytes)?;
        if let Some(ref cipher) = self.send {
            if let Some(range) = payload {
                let span = bytes
                    .get_mut(range)
                    .ok_or(TakionError::InvalidPacket("加密范围"))?;
                cipher.apply_at(
                    position
                        .checked_add(16)
                        .ok_or(psengine_crypto::CryptoError::KeyPositionOverflow)?,
                    span,
                )?;
            }
            let normalized = normalize(bytes, layout);
            let mac = cipher.gmac_at(position, &normalized)?;
            bytes[layout.mac..layout.mac + 4].copy_from_slice(&mac);
        } else if position != 0 || payload.is_some() {
            return Err(TakionError::InvalidPhase("等待媒体密钥"));
        }
        Ok(())
    }
    /// 验证与提交分离；协议语义验证成功后调用 commit。
    pub fn open(&self, bytes: &[u8], payload: Option<Range<usize>>) -> Result<OpenedPacket> {
        let l = layout(bytes)?;
        let low = u32::from_be_bytes(bytes[l.key..l.key + 4].try_into().unwrap());
        let mut output = bytes.to_vec();
        let (position, verified) = if let Some(ref cipher) = self.receive {
            let position = self.receive_position.candidate(low)?;
            let proof =
                cipher.verify_at(position, &normalize(bytes, l), &bytes[l.mac..l.mac + 4])?;
            if let Some(range) = payload {
                let span = output
                    .get_mut(range)
                    .ok_or(TakionError::InvalidPacket("解密范围"))?;
                cipher.apply_at(
                    position
                        .checked_add(16)
                        .ok_or(psengine_crypto::CryptoError::KeyPositionOverflow)?,
                    span,
                )?;
            }
            (position, Some(proof))
        } else {
            if low != 0 || bytes[l.mac..l.mac + 4] != [0; 4] || payload.is_some() {
                return Err(TakionError::InvalidPhase("等待媒体密钥"));
            }
            (0, None)
        };
        Ok(OpenedPacket {
            bytes: output,
            position,
            verified,
        })
    }
    pub fn commit(&mut self, opened: &OpenedPacket) {
        if let Some(proof) = &opened.verified {
            self.receive_position.commit(proof);
        }
    }
}
#[derive(Clone, Copy)]
struct Layout {
    mac: usize,
    key: usize,
    zero_key: bool,
}
fn layout(b: &[u8]) -> Result<Layout> {
    let l = match packet_type(b)? {
        0 => Layout {
            mac: 5,
            key: 9,
            zero_key: true,
        },
        2 | 3 => Layout {
            mac: 10,
            key: 14,
            zero_key: false,
        },
        5 => Layout {
            mac: 7,
            key: 11,
            zero_key: true,
        },
        1 | 6 => Layout {
            mac: 8,
            key: 4,
            zero_key: false,
        },
        _ => return Err(TakionError::InvalidPacket("GMAC 包类型")),
    };
    if b.len() < l.mac + 4 || b.len() < l.key + 4 {
        return Err(TakionError::InvalidPacket("GMAC 头长度"));
    }
    Ok(l)
}
fn normalize(b: &[u8], l: Layout) -> Vec<u8> {
    let mut v = b.to_vec();
    v[l.mac..l.mac + 4].fill(0);
    if l.zero_key {
        v[l.key..l.key + 4].fill(0);
    }
    v
}
