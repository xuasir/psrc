//! STUN/NAT/双向候选探测；独立实现依据 docs/protocol/holepunch.md。
mod gather;
mod mapping;
mod nat;
mod probe;
mod punch;
pub mod stun;
mod targets;
pub mod upnp;
use crate::{RemoteError, Result};
use app_core::CancellationToken;
pub use gather::*;
pub use mapping::*;
pub use nat::*;
pub use probe::*;
pub use punch::*;
use std::{
    future::Future,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct HolePunchConfig {
    pub stun: stun::StunConfig,
    pub max_sockets: usize,
    pub probe_sockets: usize,
    pub port_guesses: usize,
    pub force_port_guessing: bool,
    pub predictions: usize,
    pub random_targets: usize,
    pub max_targets: usize,
    pub derived: usize,
    pub retry_interval: Duration,
    pub attempts: u8,
    pub reverse_timeout: Duration,
    pub max_packets: usize,
}
impl Default for HolePunchConfig {
    fn default() -> Self {
        Self {
            stun: Default::default(),
            max_sockets: 256,
            probe_sockets: 250,
            port_guesses: 75,
            force_port_guessing: true,
            predictions: 8,
            random_targets: 24,
            max_targets: 32768,
            derived: 3,
            retry_interval: Duration::from_millis(500),
            attempts: 20,
            reverse_timeout: Duration::from_secs(1),
            max_packets: 8192,
        }
    }
}
impl HolePunchConfig {
    pub fn validate(&self) -> Result<()> {
        self.stun.validate()?;
        if !(1..=512).contains(&self.max_sockets)
            || self.probe_sockets > 512
            || self.port_guesses > crate::signaling::MAX_CANDIDATES - 2
            || self.predictions > 16
            || self.random_targets > 32
            || !(1..=65536).contains(&self.max_targets)
            || self.derived > 3
            || self.attempts == 0
            || self.attempts > 40
            || self.retry_interval.is_zero()
            || self.retry_interval > Duration::from_secs(2)
            || self.reverse_timeout.is_zero()
            || self.reverse_timeout > Duration::from_secs(5)
            || !(64..=65536).contains(&self.max_packets)
        {
            return Err(RemoteError::Config("候选/打洞预算"));
        }
        Ok(())
    }
}
pub(crate) async fn bounded<T>(
    future: impl Future<Output = Result<T>>,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<T> {
    check(deadline, token)?;
    tokio::select! {
        result = future => { check(deadline, token)?; result },
        _ = tokio::time::sleep_until(deadline.into()) => Err(RemoteError::Timeout("UDP准备")),
        _ = async { while !token.is_cancelled() { tokio::time::sleep(Duration::from_millis(10)).await; } } => Err(RemoteError::Cancelled),
    }
}
pub(crate) fn check(deadline: Instant, token: &CancellationToken) -> Result<()> {
    if token.is_cancelled() {
        return Err(RemoteError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(RemoteError::Timeout("UDP准备"));
    }
    Ok(())
}
