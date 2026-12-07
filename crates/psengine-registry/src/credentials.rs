use crate::RegistrationProtocolError;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct AccountId([u8; 8]);

impl AccountId {
    pub fn from_psn_account(account: u64) -> Result<Self, RegistrationProtocolError> {
        if account == 0 {
            return Err(account_error());
        }
        Ok(Self(account.to_le_bytes()))
    }
    pub fn parse(value: &str) -> Result<Self, RegistrationProtocolError> {
        let bytes = STANDARD.decode(value.trim()).map_err(|_| account_error())?;
        let bytes: [u8; 8] = bytes.try_into().map_err(|_| account_error())?;
        Ok(Self(bytes))
    }
    pub fn as_bytes(&self) -> &[u8; 8] {
        &self.0
    }
    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0)
    }
}

fn account_error() -> RegistrationProtocolError {
    RegistrationProtocolError::InvalidInput("Account ID 需要标准 Base64 编码的 8 字节值".into())
}

#[derive(Clone, PartialEq, Eq)]
pub struct PairingPin([u8; 8]);

impl PairingPin {
    pub fn parse(value: &str) -> Result<Self, RegistrationProtocolError> {
        if value.len() != 8 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(RegistrationProtocolError::InvalidInput(
                "配对 PIN 需要 8 个 ASCII 数字".into(),
            ));
        }
        Ok(Self(value.as_bytes().try_into().expect("validated length")))
    }
    pub fn value(&self) -> u32 {
        self.0
            .iter()
            .fold(0, |value, digit| value * 10 + u32::from(digit - b'0'))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct OnlineId(String);

impl OnlineId {
    pub fn parse(value: &str) -> Result<Self, RegistrationProtocolError> {
        let value = value.trim();
        if !(3..=16).contains(&value.len())
            || !value.as_bytes()[0].is_ascii_alphabetic()
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(RegistrationProtocolError::InvalidInput(
                "Online ID 需要 3–16 个 ASCII 字符，以字母开头，支持字母、数字、连字符和下划线"
                    .into(),
            ));
        }
        Ok(Self(value.into()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

macro_rules! redacted_debug {
    ($name:ident) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "([REDACTED])"))
            }
        }
    };
}
redacted_debug!(AccountId);
redacted_debug!(PairingPin);
redacted_debug!(OnlineId);

impl Drop for PairingPin {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}
impl Drop for AccountId {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}
impl Drop for OnlineId {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}
