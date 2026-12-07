//! 按字节位置的媒体加解密及 GMAC，独立依据 docs/protocol/gkcrypt.md。
use crate::CryptoError;
use aes::{
    cipher::{BlockEncrypt, KeyInit},
    Aes128,
};
use aes_gcm::{aead::AeadInPlace, AesGcm};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

pub const MEDIA_PACKET_MAX_SIZE: usize = 64 * 1024;
pub const MEDIA_GMAC_SIZE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaDirection {
    ClientToHost,
    HostToClient,
}
impl MediaDirection {
    fn index(self) -> u8 {
        match self {
            Self::ClientToHost => 2,
            Self::HostToClient => 3,
        }
    }
}
pub struct MediaCipher {
    aes: Aes128,
    iv: Zeroizing<[u8; 16]>,
    gmac_base: Zeroizing<[u8; 16]>,
}
impl std::fmt::Debug for MediaCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaCipher([REDACTED])")
    }
}
impl MediaCipher {
    pub fn new(
        direction: MediaDirection,
        handshake_key: &[u8; 16],
        shared_secret: &[u8; 32],
    ) -> Self {
        let (key, iv) = derive_material(direction.index(), handshake_key, shared_secret);
        let aes = Aes128::new((&*key).into());
        let gmac_base = fold_hash(&key, &iv);
        Self { aes, iv, gmac_base }
    }
    pub fn apply_at(&self, position: u64, payload: &mut [u8]) -> Result<(), CryptoError> {
        check_span(position, payload.len())?;
        let mut processed = 0;
        while processed < payload.len() {
            let current = position + processed as u64;
            let offset = (current % 16) as usize;
            let mut block = self.nonce(current / 16).into();
            self.aes.encrypt_block(&mut block);
            let count = (16 - offset).min(payload.len() - processed);
            for i in 0..count {
                payload[processed + i] ^= block[offset + i];
            }
            block.zeroize();
            processed += count;
        }
        Ok(())
    }
    pub fn gmac_at(
        &self,
        position: u64,
        packet: &[u8],
    ) -> Result<[u8; MEDIA_GMAC_SIZE], CryptoError> {
        check_span(position, packet.len())?;
        let key = self.gmac_key(position);
        let nonce = Zeroizing::new(self.nonce(position / 16));
        authenticate(&key, &nonce, packet)
    }
    pub fn verify_at(
        &self,
        position: u64,
        packet: &[u8],
        tag: &[u8],
    ) -> Result<VerifiedMediaPosition, CryptoError> {
        if tag.len() != MEDIA_GMAC_SIZE {
            return Err(CryptoError::AuthenticationFailed);
        }
        let computed = self.gmac_at(position, packet)?;
        if computed.as_slice().ct_eq(tag).unwrap_u8() != 1 {
            return Err(CryptoError::AuthenticationFailed);
        }
        Ok(VerifiedMediaPosition { position })
    }
    /// 认证完整的归一化包后处理其加密 payload，认证失败保留原数据。
    pub fn open_packet(
        &self,
        position: u64,
        authenticated_packet: &[u8],
        encrypted_payload: &mut [u8],
        tag: &[u8],
    ) -> Result<VerifiedMediaPosition, CryptoError> {
        check_span(position, encrypted_payload.len())?;
        let verified = self.verify_at(position, authenticated_packet, tag)?;
        self.apply_at(position, encrypted_payload)?;
        Ok(verified)
    }
    fn nonce(&self, blocks: u64) -> [u8; 16] {
        u128::from_le_bytes(*self.iv)
            .wrapping_add(blocks as u128)
            .to_le_bytes()
    }
    fn gmac_key(&self, position: u64) -> Zeroizing<[u8; 16]> {
        let index = position.saturating_sub(1) / 45_000;
        if index == 0 {
            return Zeroizing::new(*self.gmac_base);
        }
        let nonce = Zeroizing::new(self.nonce(index * 44_910));
        fold_hash(&self.gmac_base, &nonce)
    }
}
fn derive_material(
    index: u8,
    handshake_key: &[u8; 16],
    shared_secret: &[u8; 32],
) -> (Zeroizing<[u8; 16]>, Zeroizing<[u8; 16]>) {
    let mut input = Zeroizing::new([0; 21]);
    input[0] = 1;
    input[1] = index;
    input[3..19].copy_from_slice(handshake_key);
    input[19] = 1;
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(shared_secret).expect("HMAC key");
    mac.update(&*input);
    let material = Zeroizing::new(<[u8; 32]>::from(mac.finalize().into_bytes()));
    (
        Zeroizing::new(material[..16].try_into().unwrap()),
        Zeroizing::new(material[16..].try_into().unwrap()),
    )
}
fn authenticate(
    key: &[u8; 16],
    nonce: &[u8; 16],
    packet: &[u8],
) -> Result<[u8; MEDIA_GMAC_SIZE], CryptoError> {
    let gcm = AesGcm::<Aes128, aes_gcm::aead::consts::U16>::new(key.into());
    let mut tag = gcm
        .encrypt_in_place_detached(nonce.into(), packet, &mut [])
        .map_err(|_| CryptoError::MediaDataTooLarge)?;
    let result = tag[..MEDIA_GMAC_SIZE].try_into().unwrap();
    tag.zeroize();
    Ok(result)
}
fn fold_hash(key: &[u8; 16], nonce: &[u8; 16]) -> Zeroizing<[u8; 16]> {
    let mut hash = Sha256::new();
    hash.update(key);
    hash.update(nonce);
    let mut digest = hash.finalize();
    let mut folded = Zeroizing::new([0; 16]);
    for i in 0..16 {
        folded[i] = digest[i] ^ digest[i + 16];
    }
    digest.zeroize();
    folded
}
fn check_span(position: u64, length: usize) -> Result<(), CryptoError> {
    if length > MEDIA_PACKET_MAX_SIZE {
        return Err(CryptoError::MediaDataTooLarge);
    }
    position
        .checked_add(length as u64)
        .ok_or(CryptoError::KeyPositionOverflow)?;
    Ok(())
}

#[derive(Debug)]
pub struct VerifiedMediaPosition {
    position: u64,
}
impl VerifiedMediaPosition {
    pub fn value(&self) -> u64 {
        self.position
    }
}

#[derive(Debug, Default)]
pub struct MediaKeyPosition {
    committed: u64,
}
impl MediaKeyPosition {
    pub fn committed(&self) -> u64 {
        self.committed
    }
    pub fn candidate(&self, low: u32) -> Result<u64, CryptoError> {
        let previous = self.committed as u32;
        let mut high = (self.committed >> 32) as u32;
        let delta = low.wrapping_sub(previous);
        if delta == 0x8000_0000 {
            return Err(CryptoError::AmbiguousKeyPosition);
        }
        if delta > 0 && delta < 0x8000_0000 && low < previous {
            high = high
                .checked_add(1)
                .ok_or(CryptoError::KeyPositionOverflow)?;
        } else if delta > 0x8000_0000 && low > previous && high > 0 {
            high -= 1;
        }
        Ok(((high as u64) << 32) | low as u64)
    }
    pub fn commit(&mut self, verified: &VerifiedMediaPosition) {
        // 旧包验证后保留较新水位，避免乱序改变下一次跨圈判断。
        self.committed = self.committed.max(verified.position);
    }
    pub fn authenticate_low(
        &mut self,
        cipher: &MediaCipher,
        low: u32,
        packet: &[u8],
        tag: &[u8],
    ) -> Result<VerifiedMediaPosition, CryptoError> {
        let position = self.candidate(low)?;
        let verified = cipher.verify_at(position, packet, tag)?;
        self.commit(&verified);
        Ok(verified)
    }
}

#[cfg(test)]
#[path = "original_media_tests.rs"]
mod original_tests;
