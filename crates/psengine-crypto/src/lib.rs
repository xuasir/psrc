//! 注册/会话及媒体密码学，规格见 docs/protocol/rpcrypt.md 与 gkcrypt.md。
use aes::Aes128;
use cfb_mode::cipher::{AsyncStreamCipher, KeyIvInit};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;
mod registration_constants;
mod remote_registration;
pub use remote_registration::RemoteRegistrationSecrets;
mod auth;
mod auth_constants;
pub use auth::SessionCipher;
mod media_cipher;
mod media_exchange;
pub use media_cipher::*;
pub use media_exchange::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationCipherFamily {
    Ps4Legacy,
    Ps4Modern,
    Ps5,
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("密码学随机数生成失败")]
    RandomUnavailable,
    #[error("远程自动注册需要PS4现代或PS5协议")]
    UnsupportedRemoteRegistration,
    #[error("配对 PIN 数值超出 8 位范围")]
    InvalidPin,
    #[error("椭圆曲线密钥无效")]
    InvalidCurveKey,
    #[error("协议认证失败")]
    AuthenticationFailed,
    #[error("媒体数据超出协议上限")]
    MediaDataTooLarge,
    #[error("媒体密钥位置溢出")]
    KeyPositionOverflow,
    #[error("媒体密钥位置存在半区间歧义")]
    AmbiguousKeyPosition,
}

pub struct RegistrationCipher {
    family: RegistrationCipherFamily,
    seed: Zeroizing<[u8; 16]>,
    key: Zeroizing<[u8; 16]>,
    remote_token: Option<Zeroizing<[u8; 16]>>,
    prefix: [u8; 480],
}

impl std::fmt::Debug for RegistrationCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RegistrationCipher([REDACTED])")
    }
}

impl RegistrationCipher {
    pub fn random(family: RegistrationCipherFamily, pin: u32) -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0; 16]);
        getrandom::getrandom(&mut *seed).map_err(|_| CryptoError::RandomUnavailable)?;
        Self::from_seed(family, *seed, pin)
    }

    pub fn from_seed(
        family: RegistrationCipherFamily,
        seed: [u8; 16],
        pin: u32,
    ) -> Result<Self, CryptoError> {
        Self::from_seed_with_prefix(family, seed, pin, [b'A'; 480])
    }

    /// 完整前缀携带现代注册选择器；构造后保持前缀与密钥绑定。
    pub fn from_seed_with_prefix(
        family: RegistrationCipherFamily,
        seed: [u8; 16],
        pin: u32,
        prefix: [u8; 480],
    ) -> Result<Self, CryptoError> {
        if pin > 99_999_999 {
            return Err(CryptoError::InvalidPin);
        }
        let selector = (prefix[0x18d] & 31) as usize;
        let base = match family {
            RegistrationCipherFamily::Ps4Legacy => constants(family).0,
            RegistrationCipherFamily::Ps4Modern => registration_constants::PS4_KEY[selector],
            RegistrationCipherFamily::Ps5 => registration_constants::PS5_KEY[selector],
        };
        let mut key = Zeroizing::new(base);
        let offset = if family == RegistrationCipherFamily::Ps4Legacy {
            0
        } else {
            12
        };
        for (i, byte) in pin.to_be_bytes().into_iter().enumerate() {
            key[offset + i] ^= byte;
        }
        Ok(Self {
            family,
            seed: Zeroizing::new(seed),
            key,
            remote_token: None,
            prefix,
        })
    }

    pub fn iv(&self, counter: u64) -> [u8; 16] {
        let mut mac = Hmac::<Sha256>::new_from_slice(&constants(self.family).2)
            .expect("fixed HMAC key length");
        mac.update(&*self.seed);
        mac.update(&counter.to_be_bytes());
        let hash = mac.finalize().into_bytes();
        hash[..16].try_into().expect("SHA-256 output length")
    }

    pub fn encrypt(&self, counter: u64, plaintext: &[u8]) -> Vec<u8> {
        let mut output = plaintext.to_vec();
        let iv = self.iv(counter);
        cfb_mode::Encryptor::<Aes128>::new((&*self.key).into(), (&iv).into()).encrypt(&mut output);
        output
    }

    pub fn decrypt(&self, counter: u64, ciphertext: &[u8]) -> Zeroizing<Vec<u8>> {
        let mut output = Zeroizing::new(ciphertext.to_vec());
        let iv = self.iv(counter);
        cfb_mode::Decryptor::<Aes128>::new((&*self.key).into(), (&iv).into()).decrypt(&mut output);
        output
    }

    pub fn request_payload(&self, inner_header: &[u8]) -> Vec<u8> {
        let mut prefix = self.prefix.to_vec();
        let selector = (prefix[0] >> 3) as usize;
        let zero = match self.family {
            RegistrationCipherFamily::Ps4Legacy => constants(self.family).1,
            RegistrationCipherFamily::Ps4Modern => registration_constants::PS4_ZERO_TOKEN[selector],
            RegistrationCipherFamily::Ps5 => registration_constants::PS5_ZERO_TOKEN[selector],
        };
        let mut token = [0; 16];
        for i in 0..16 {
            let bias = match self.family {
                RegistrationCipherFamily::Ps4Legacy | RegistrationCipherFamily::Ps4Modern => {
                    (i as u8).wrapping_add(0x29)
                }
                RegistrationCipherFamily::Ps5 => (i as u8).wrapping_sub(0x2d),
            };
            token[i] = if self.family == RegistrationCipherFamily::Ps4Legacy {
                self.seed[i].wrapping_sub(bias) ^ (zero[i] ^ 0_u8.wrapping_sub(bias))
            } else {
                (self.seed[i] ^ zero[i].wrapping_sub(bias)).wrapping_add(bias)
            };
        }
        if let Some(remote) = &self.remote_token {
            token.copy_from_slice(&**remote);
        }
        if self.family == RegistrationCipherFamily::Ps4Legacy {
            prefix[0x11c..0x12c].copy_from_slice(&token);
        } else {
            prefix[0xc7..0xcf].copy_from_slice(&token[8..]);
            prefix[0x191..0x199].copy_from_slice(&token[..8]);
        }
        prefix.extend(self.encrypt(0, inner_header));
        prefix
    }
}

fn bytes(value: &str) -> [u8; 16] {
    let mut output = [0; 16];
    for (i, byte) in output.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).expect("protocol constant");
    }
    output
}

// 固定前缀的基础 key、零种子观察、IV key，均对应规格中的行为数据。
fn constants(family: RegistrationCipherFamily) -> ([u8; 16], [u8; 16], [u8; 16]) {
    let values = match family {
        RegistrationCipherFamily::Ps4Legacy => (
            "3f1cc4b6dcbb3ecc50baedef9734c7c9",
            "363a49ee0e6fd95533c0d0b45bf809cc",
            "ac078883c83a1fe811463af39ee3e377",
        ),
        RegistrationCipherFamily::Ps4Modern => (
            "cebcb640080776047b85e85bf3ec9463",
            "88152924bede7176d757dbaea0028090",
            "20d66f5904ea7c14e557ffc52e488ac8",
        ),
        RegistrationCipherFamily::Ps5 => (
            "d860e146bdb0bd94b460070bb14fe723",
            "7b0b368bfed4e0483d1f1785e0756b67",
            "464687b349ca8ce859c5270f5d7a69d6",
        ),
    };
    (bytes(values.0), bytes(values.1), bytes(values.2))
}

#[cfg(test)]
mod original_registration_tests;
