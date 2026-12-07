//! PSN服务与通知协商；独立实现依据 docs/protocol/psn-signaling.md。
mod credentials;
mod http;
mod message;
mod notification;
mod push;
mod session;
use crate::{RemoteError, Result};
use app_core::CancellationToken;
pub use credentials::*;
pub use http::{
    CreationStore, Endpoints, FileCreationStore, PendingCreation, PsnClient, PsnRequestFailure,
};
pub use message::*;
pub use notification::*;
pub use session::*;
use std::{
    future::Future,
    time::{Duration, Instant},
};
#[derive(Debug, Clone)]
pub struct SignalConfig {
    pub creation_timeout: Duration,
    pub cleanup_timeout: Duration,
    pub stage_timeout: Duration,
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
    pub notices: usize,
    pub notice_bytes: usize,
}
impl Default for SignalConfig {
    fn default() -> Self {
        Self {
            creation_timeout: Duration::from_secs(5),
            cleanup_timeout: Duration::from_secs(3),
            stage_timeout: Duration::from_secs(30),
            ping_interval: Duration::from_secs(5),
            pong_timeout: Duration::from_secs(5),
            notices: 64,
            notice_bytes: 65536,
        }
    }
}
impl SignalConfig {
    pub fn validate(&self) -> Result<()> {
        if [self.stage_timeout, self.ping_interval, self.pong_timeout]
            .iter()
            .any(|d| d.is_zero() || *d > Duration::from_secs(120))
            || self.creation_timeout.is_zero()
            || self.creation_timeout > Duration::from_secs(5)
            || self.cleanup_timeout.is_zero()
            || self.cleanup_timeout > Duration::from_secs(3)
            || !(1..=512).contains(&self.notices)
            || !(1024..=1024 * 1024).contains(&self.notice_bytes)
        {
            return Err(RemoteError::Config("PSN通知预算/截止时间"));
        }
        Ok(())
    }
}

pub(super) async fn bounded<T>(
    future: impl Future<Output = Result<T>>,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<T> {
    if token.is_cancelled() {
        return Err(RemoteError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(RemoteError::Timeout("PSN阶段"));
    }
    tokio::select! {
        result = future => result,
        _ = tokio::time::sleep_until(deadline.into()) => Err(RemoteError::Timeout("PSN阶段")),
        _ = async { while !token.is_cancelled() { tokio::time::sleep(Duration::from_millis(10)).await; } } => Err(RemoteError::Cancelled),
    }
}
pub(super) fn uuid(value: &str) -> Result<()> {
    if value.len() != 36
        || !value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(RemoteError::Invalid("PSN会话UUID"));
    }
    Ok(())
}
pub(super) fn random_uuid() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::getrandom(&mut bytes).map_err(|_| RemoteError::Config("PSN随机源"))?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
