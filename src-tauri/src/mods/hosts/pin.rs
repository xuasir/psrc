//! 主机登录 PIN 独立保存在系统凭据库，普通 JSON 保存主机偏好。
use crate::error::{AppError, AppResult};
use zeroize::Zeroizing;

fn entry(host_id: &str) -> AppResult<keyring::Entry> {
    if host_id.is_empty() || host_id.len() > 200 {
        return Err(AppError::InvalidParams("主机 ID 无效".into()));
    }
    keyring::Entry::new("app.psrc.console-pin", host_id)
        .map_err(|_| AppError::Internal("主机 PIN 凭据库不可用".into()))
}
pub(crate) fn read(host_id: &str) -> AppResult<Option<Zeroizing<String>>> {
    match entry(host_id)?.get_password() {
        Ok(pin) => Ok(Some(Zeroizing::new(pin))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(AppError::Internal("主机 PIN 读取失败".into())),
    }
}
pub(crate) fn write(host_id: &str, pin: &str) -> AppResult<()> {
    if pin.len() != 4 || !pin.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AppError::InvalidParams("登录 PIN 需要 4 位数字".into()));
    }
    entry(host_id)?
        .set_password(pin)
        .map_err(|_| AppError::Internal("主机 PIN 保存失败".into()))
}
pub(crate) fn remove(host_id: &str) -> AppResult<()> {
    match entry(host_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(AppError::Internal("主机 PIN 清理失败".into())),
    }
}
