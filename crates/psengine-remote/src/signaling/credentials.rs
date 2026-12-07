//! PSN令牌/身份端口复用app-psn，规格见 docs/protocol/psn-signaling.md。
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{future::Future, pin::Pin, time::Instant};
use zeroize::Zeroizing;

pub struct PsnCredentials {
    pub account_id: u64,
    token: Zeroizing<String>,
}
impl PsnCredentials {
    pub fn from_identity(identity: &app_psn::Identity, token: String) -> Result<Self> {
        let account = STANDARD
            .decode(&identity.account_id)
            .map_err(|_| RemoteError::Identity)?;
        if account.len() != 8 {
            return Err(RemoteError::Identity);
        }
        Self::new(u64::from_le_bytes(account.try_into().unwrap()), token)
    }
    pub fn new(account_id: u64, token: String) -> Result<Self> {
        let token = Zeroizing::new(token);
        if account_id == 0
            || token.is_empty()
            || token.len() > 8192
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(RemoteError::Identity);
        }
        Ok(Self { account_id, token })
    }
    pub(super) fn bearer(&self) -> &str {
        &self.token
    }
}
impl std::fmt::Debug for PsnCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PsnCredentials([REDACTED])")
    }
}
pub type CredentialsFuture<'a> = Pin<Box<dyn Future<Output = Result<PsnCredentials>> + Send + 'a>>;
/// 平台提供已有令牌并通过app-psn刷新、持久化；刷新只发生在明确401后。
pub trait PsnCredentialProvider: Send + Sync {
    fn credentials<'a>(
        &'a self,
        refresh: bool,
        deadline: Instant,
        token: &'a CancellationToken,
    ) -> CredentialsFuture<'a>;
}
