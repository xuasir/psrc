//! 会话认证派生，依据 docs/protocol/rpcrypt.md 的会话规格。
use crate::{auth_constants::*, bytes, RegistrationCipher, RegistrationCipherFamily};
use zeroize::Zeroizing;

pub struct SessionCipher(RegistrationCipher);
impl std::fmt::Debug for SessionCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCipher([REDACTED])")
    }
}
impl SessionCipher {
    pub fn new(family: RegistrationCipherFamily, nonce: [u8; 16], morning: [u8; 16]) -> Self {
        let morning = Zeroizing::new(morning);
        let mut key = Zeroizing::new([0; 16]);
        let mut seed = Zeroizing::new([0; 16]);
        let a_slot = usize::from(nonce[0] >> 3);
        let b_slot = usize::from(nonce[7] >> 3);
        let legacy_a = bytes("0149879b65398b394b3a8d48c30aef51");
        let legacy_b = bytes("e1ec9c3addbd0885fc0e1d789032c004");
        for i in 0..16 {
            let index = i as u8;
            match family {
                RegistrationCipherFamily::Ps4Legacy => {
                    seed[i] = nonce[i].wrapping_sub(index).wrapping_sub(0x27) ^ legacy_a[i];
                    key[i] =
                        morning[i].wrapping_sub(index).wrapping_add(0x34) ^ legacy_b[i] ^ nonce[i];
                }
                RegistrationCipherFamily::Ps4Modern => {
                    seed[i] = nonce[i].wrapping_add(0x36).wrapping_add(index) ^ PS4_A[a_slot][i];
                    key[i] = (PS4_B[b_slot][i] ^ morning[i])
                        .wrapping_add(0x21)
                        .wrapping_add(index)
                        ^ nonce[i];
                }
                RegistrationCipherFamily::Ps5 => {
                    seed[i] = nonce[i].wrapping_sub(0x2d).wrapping_sub(index) ^ PS5_A[a_slot][i];
                    key[i] = morning[i].wrapping_add(0x18).wrapping_add(index)
                        ^ nonce[i]
                        ^ PS5_B[b_slot][i];
                }
            }
        }
        Self(RegistrationCipher {
            family,
            seed,
            key,
            remote_token: None,
            prefix: [b'A'; 480],
        })
    }
    pub fn iv(&self, counter: u64) -> [u8; 16] {
        self.0.iv(counter)
    }
    pub fn encrypt(&self, counter: u64, plaintext: &[u8]) -> Vec<u8> {
        self.0.encrypt(counter, plaintext)
    }
    pub fn decrypt(&self, counter: u64, ciphertext: &[u8]) -> Zeroizing<Vec<u8>> {
        self.0.decrypt(counter, ciphertext)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_selector_outputs_match_reference_observations() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/session.json")).unwrap();
        for row in fixtures["observations"].as_array().unwrap() {
            let family = if row["profile"] == "ps5V1" {
                RegistrationCipherFamily::Ps5
            } else {
                RegistrationCipherFamily::Ps4Modern
            };
            let slot = row["slot"].as_u64().unwrap() as u8;
            let mut nonce = [0; 16];
            nonce[0] = slot * 8;
            assert_eq!(
                *SessionCipher::new(family, nonce, [0; 16]).0.seed,
                bytes(row["seedObservation"].as_str().unwrap())
            );
            nonce[0] = 0;
            nonce[7] = slot * 8;
            assert_eq!(
                *SessionCipher::new(family, nonce, [0; 16]).0.key,
                bytes(row["keyObservation"].as_str().unwrap())
            );
        }
    }
}

#[cfg(test)]
#[path = "original_auth_tests.rs"]
mod original_tests;
