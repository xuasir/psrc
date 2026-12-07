//! PSN会话内注册派生；独立实现依据 docs/protocol/rpcrypt.md。
use super::*;
#[derive(Clone)]
pub struct RemoteRegistrationSecrets {
    pub data1: Zeroizing<[u8; 16]>,
    pub data2: Zeroizing<[u8; 16]>,
    pub custom: Zeroizing<[u8; 16]>,
}
impl std::fmt::Debug for RemoteRegistrationSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteRegistrationSecrets([REDACTED])")
    }
}
impl RegistrationCipher {
    pub fn random_remote(
        family: RegistrationCipherFamily,
        secrets: &RemoteRegistrationSecrets,
    ) -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0; 16]);
        getrandom::getrandom(&mut *seed).map_err(|_| CryptoError::RandomUnavailable)?;
        Self::from_remote_seed(family, *seed, secrets)
    }
    pub fn from_remote_seed(
        family: RegistrationCipherFamily,
        seed: [u8; 16],
        secrets: &RemoteRegistrationSecrets,
    ) -> Result<Self, CryptoError> {
        let (bias, zero) = match family {
            RegistrationCipherFamily::Ps4Modern => (
                0u8.wrapping_sub(0x29),
                bytes("883d2b2c4262939669eb65b6a0068090"),
            ),
            RegistrationCipherFamily::Ps5 => (0x2b, bytes("831d489d00da224a41611b871e8b9799")),
            RegistrationCipherFamily::Ps4Legacy => {
                return Err(CryptoError::UnsupportedRemoteRegistration)
            }
        };
        let transport = Self {
            family,
            seed: secrets.data2.clone(),
            key: secrets.data1.clone(),
            remote_token: None,
            prefix: [b'A'; 480],
        };
        let encrypted = Zeroizing::new(transport.encrypt(0, &*secrets.custom));
        let mut key = Zeroizing::new(constants(family).0);
        let mut token = Zeroizing::new([0; 16]);
        for i in 0..16 {
            key[i] ^= encrypted[i];
            let offset = bias.wrapping_sub(i as u8);
            let mask = zero[i] ^ offset;
            token[i] = seed[i].wrapping_add(offset) ^ mask;
        }
        Ok(Self {
            family,
            seed: Zeroizing::new(seed),
            key,
            remote_token: Some(token),
            prefix: [b'A'; 480],
        })
    }
}
