//! secp256k1 握手与公钥认证，依据 docs/protocol/gkcrypt.md。
use crate::CryptoError;
use hmac::{Hmac, Mac};
use k256::{elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use sha2::Sha256;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PeerKeyAuthentication {
    #[default]
    VerifyHmac,
    /// 由外层握手确认的参考兼容模式，调用方需明确记录互操作依据。
    HandshakeAccepted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaKeyOffer {
    pub public_key: [u8; 65],
    pub authentication: [u8; 32],
}

pub struct MediaKeyExchange {
    private: SecretKey,
}
impl std::fmt::Debug for MediaKeyExchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaKeyExchange([REDACTED])")
    }
}
impl MediaKeyExchange {
    pub fn random() -> Result<Self, CryptoError> {
        let mut bytes = Zeroizing::new([0; 32]);
        for _ in 0..8 {
            getrandom::getrandom(&mut *bytes).map_err(|_| CryptoError::RandomUnavailable)?;
            if let Ok(private) = SecretKey::from_slice(&*bytes) {
                return Ok(Self { private });
            }
        }
        Err(CryptoError::RandomUnavailable)
    }
    pub fn from_private_key(bytes: &[u8; 32]) -> Result<Self, CryptoError> {
        let private = SecretKey::from_slice(bytes).map_err(|_| CryptoError::InvalidCurveKey)?;
        Ok(Self { private })
    }
    pub fn offer(&self, handshake_key: &[u8; 16]) -> MediaKeyOffer {
        let encoded = self.private.public_key().to_encoded_point(false);
        let public_key: [u8; 65] = encoded
            .as_bytes()
            .try_into()
            .expect("uncompressed secp256k1 key");
        let mut mac = Hmac::<Sha256>::new_from_slice(handshake_key).expect("HMAC key");
        mac.update(&public_key);
        MediaKeyOffer {
            public_key,
            authentication: mac.finalize().into_bytes().into(),
        }
    }
    pub fn derive_shared(
        &self,
        peer_key: &[u8],
        peer_authentication: &[u8],
        handshake_key: &[u8; 16],
        policy: PeerKeyAuthentication,
    ) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
        if peer_key.len() != 65 || peer_key[0] != 4 {
            return Err(CryptoError::InvalidCurveKey);
        }
        let public =
            PublicKey::from_sec1_bytes(peer_key).map_err(|_| CryptoError::InvalidCurveKey)?;
        if peer_authentication.len() != 32 {
            return Err(CryptoError::AuthenticationFailed);
        }
        if policy == PeerKeyAuthentication::VerifyHmac {
            let mut mac = Hmac::<Sha256>::new_from_slice(handshake_key).expect("HMAC key");
            mac.update(peer_key);
            mac.verify_slice(peer_authentication)
                .map_err(|_| CryptoError::AuthenticationFailed)?;
        }
        let shared =
            k256::ecdh::diffie_hellman(self.private.to_nonzero_scalar(), public.as_affine());
        Ok(Zeroizing::new((*shared.raw_secret_bytes()).into()))
    }
}

pub fn random_media_handshake_key() -> Result<Zeroizing<[u8; 16]>, CryptoError> {
    let mut key = Zeroizing::new([0; 16]);
    getrandom::getrandom(&mut *key).map_err(|_| CryptoError::RandomUnavailable)?;
    Ok(key)
}
