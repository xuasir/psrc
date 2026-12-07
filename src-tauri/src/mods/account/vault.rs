use app_psn::{Identity, Tokens};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;
use crate::error::{AppError, AppResult};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedAccount {
    pub tokens: Tokens,
    pub identity: Identity,
    pub expires_at: u64,
}
impl Drop for SavedAccount {
    fn drop(&mut self) {
        self.tokens.access_token.zeroize(); self.tokens.refresh_token.zeroize();
    }
}
fn entry() -> AppResult<keyring::Entry> {
    keyring::Entry::new("app.psrc.psn", "current-account")
        .map_err(|_| AppError::Internal("PSN 钥匙串入口不可用".into()))
}
pub(super) fn load() -> AppResult<Option<SavedAccount>> {
    let bytes = match entry()?.get_secret() {
        Ok(bytes) => zeroize::Zeroizing::new(bytes),
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => return Err(AppError::Internal("读取 PSN 钥匙串失败".into())),
    };
    let account: SavedAccount = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::Internal("PSN 凭据格式无效，请重新登录".into()))?;
    psengine_remote::signaling::PsnCredentials::from_identity(&account.identity, account.tokens.access_token.clone())
        .map_err(|_| AppError::Internal("PSN 凭据身份无效，请重新登录".into()))?;
    Ok(Some(account))
}
pub(super) fn save(account: &SavedAccount) -> AppResult<()> {
    let bytes = zeroize::Zeroizing::new(serde_json::to_vec(account)?);
    entry()?.set_secret(&bytes).map_err(|_| AppError::Internal("保存 PSN 钥匙串失败".into()))
}
pub(super) fn remove() -> AppResult<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(AppError::Internal("清理 PSN 钥匙串失败".into())),
    }
}
