//! 单次注册密码学上下文，依据 docs/protocol/rpcrypt.md。
use crate::*;
use psengine_crypto::{RegistrationCipher, RegistrationCipherFamily};
use std::sync::Mutex;

pub struct RpRegistrationCryptoProvider {
    active: Mutex<Option<(String, RegistrationCipher)>>,
}

impl Default for RpRegistrationCryptoProvider {
    fn default() -> Self {
        Self {
            active: Mutex::new(None),
        }
    }
}

pub(crate) fn cipher_family(profile: RegistrationProtocolProfile) -> RegistrationCipherFamily {
    match profile {
        RegistrationProtocolProfile::Ps4V8 | RegistrationProtocolProfile::Ps4V9 => {
            RegistrationCipherFamily::Ps4Legacy
        }
        RegistrationProtocolProfile::Ps4V10 => RegistrationCipherFamily::Ps4Modern,
        RegistrationProtocolProfile::Ps5V1 => RegistrationCipherFamily::Ps5,
    }
}

impl RegistrationCryptoProvider for RpRegistrationCryptoProvider {
    fn encrypt_prepare(
        &self,
        input: &LanPrepareCryptoInput,
    ) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
        let cipher = RegistrationCipher::random(cipher_family(input.profile), input.pin.value())
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        let encrypted_payload_bytes = cipher.request_payload(input.inner_header.as_bytes());
        *self
            .active
            .lock()
            .map_err(|_| RegistrationProtocolError::Unavailable)? =
            Some((input.plan_id.clone(), cipher));
        Ok(LanPrepareCryptoOutput {
            encrypted_payload_bytes,
            metadata: LanEncryptionPlaceholder {
                scheme: "rp-aes128-cfb128".into(),
                counter: 0,
                nonce_hex: String::new(),
                tag_hex: String::new(),
                note: "注册期密码学".into(),
            },
        })
    }
    fn decrypt_finalize(
        &self,
        input: &LanFinalizeCryptoInput,
    ) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
        let active = self
            .active
            .lock()
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        let (plan_id, cipher) = active
            .as_ref()
            .filter(|(plan, _)| plan == &input.plan_id)
            .ok_or(RegistrationProtocolError::Cancelled)?;
        let _ = plan_id;
        Ok(LanFinalizeCryptoOutput {
            decrypted_payload_bytes: cipher.decrypt(0, &input.encrypted_payload_bytes).to_vec(),
            metadata: LanEncryptionPlaceholder {
                scheme: "rp-aes128-cfb128".into(),
                counter: 0,
                nonce_hex: String::new(),
                tag_hex: String::new(),
                note: "注册期响应".into(),
            },
        })
    }
    fn discard_context(&self, plan_id: &str) {
        if let Ok(mut active) = self.active.lock() {
            if active.as_ref().is_some_and(|(id, _)| id == plan_id) {
                *active = None;
            }
        }
    }
}
