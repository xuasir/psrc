//! RTT/双向 MTU 探测，依据 docs/protocol/senkusha.md。
mod df;
mod run;
use crate::{ConnectionConfig, Result, TakionConnection, TakionError, TakionVersion};
use app_core::CancellationToken;
use std::{
    net::UdpSocket,
    time::{Duration, Instant},
};
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    pub min_mtu: u32,
    pub max_mtu: u32,
    pub ping_count: u16,
    pub candidate_attempts: u32,
    pub total_timeout: Duration,
    pub phase_timeout: Duration,
    pub fallback: bool,
}
impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            min_mtu: 576,
            max_mtu: 1454,
            ping_count: 10,
            candidate_attempts: 3,
            total_timeout: Duration::from_secs(45),
            phase_timeout: Duration::from_secs(5),
            fallback: true,
        }
    }
}
impl ProbeConfig {
    pub fn validate(&self) -> Result<()> {
        if self.min_mtu < 576
            || self.max_mtu > 65_535
            || self.min_mtu > self.max_mtu
            || !(1..=32).contains(&self.ping_count)
            || !(1..=5).contains(&self.candidate_attempts)
            || self.phase_timeout.is_zero()
            || self.phase_timeout > Duration::from_secs(10)
            || self.total_timeout < self.phase_timeout
            || self.total_timeout > Duration::from_secs(120)
        {
            return Err(TakionError::InvalidConfig("Senkusha 配置"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeStatus {
    Measured,
    Partial { reason: String },
    Fallback { reason: String },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub mtu_in: u32,
    pub mtu_out: u32,
    pub rtt: Duration,
    pub samples: u16,
    pub df_enabled: bool,
    pub status: ProbeStatus,
}
impl ProbeResult {
    fn fallback(error: TakionError) -> Self {
        Self {
            mtu_in: 1454,
            mtu_out: 1454,
            rtt: Duration::from_micros(1000),
            samples: 0,
            df_enabled: false,
            status: ProbeStatus::Fallback {
                reason: error.to_string(),
            },
        }
    }
}
pub fn probe(
    socket: UdpSocket,
    mut connection_config: ConnectionConfig,
    config: ProbeConfig,
    cancel: CancellationToken,
) -> Result<ProbeResult> {
    config.validate()?;
    let deadline = Instant::now() + config.total_timeout;
    connection_config.handshake_timeout = connection_config
        .handshake_timeout
        .min(config.total_timeout);
    connection_config.handshake_retry = connection_config
        .handshake_retry
        .min(connection_config.handshake_timeout);
    let result = TakionConnection::connect(
        socket,
        TakionVersion::Probe,
        connection_config,
        cancel.clone(),
    )
    .and_then(|mut connection| probe_connected_until(&mut connection, &config, deadline));
    finish(result, &config, &cancel)
}
pub fn probe_connected(
    connection: &mut TakionConnection,
    config: &ProbeConfig,
) -> Result<ProbeResult> {
    config.validate()?;
    if connection.version() != TakionVersion::Probe {
        return Err(TakionError::InvalidPhase("Senkusha 需要 v7"));
    }
    let result = probe_connected_until(connection, config, Instant::now() + config.total_timeout);
    finish(result, config, connection.cancellation())
}
fn finish(
    result: Result<ProbeResult>,
    config: &ProbeConfig,
    cancel: &CancellationToken,
) -> Result<ProbeResult> {
    if cancel.is_cancelled() {
        return Err(TakionError::Cancelled);
    }
    match result {
        Err(TakionError::Cancelled) => Err(TakionError::Cancelled),
        Err(e @ TakionError::InvalidConfig(_)) => Err(e),
        Err(error) if config.fallback => Ok(ProbeResult::fallback(error)),
        r => r,
    }
}
fn probe_connected_until(
    connection: &mut TakionConnection,
    config: &ProbeConfig,
    deadline: Instant,
) -> Result<ProbeResult> {
    let result = run::run(connection, config, deadline);
    // 探测连接只服务本轮探测，结束统一回收。
    let _ = connection.send_data(
        1,
        0,
        &crate::protocol::Message::Disconnect {
            reason: "Client Disconnecting".into(),
            extended: None,
        }
        .encode()?,
    );
    connection.close();
    result
}
pub fn mtu_wait(rtt: Duration) -> Duration {
    rtt.saturating_mul(5)
        .clamp(Duration::from_millis(5), Duration::from_millis(500))
}
