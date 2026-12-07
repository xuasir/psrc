//! 同socket多服务器映射观察，规格见 docs/protocol/holepunch.md。
mod wire;
use super::{bounded, check};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
pub use wire::*;
#[derive(Debug, Clone)]
pub struct StunServer {
    pub host: String,
    pub port: u16,
}
#[derive(Debug, Clone)]
pub struct StunConfig {
    pub servers: Vec<StunServer>,
    pub attempts: u8,
    pub retry_interval: Duration,
    pub server_timeout: Duration,
}
impl Default for StunConfig {
    fn default() -> Self {
        Self {
            servers: vec![
                StunServer {
                    host: "stun.moonlight-stream.org".into(),
                    port: 3478,
                },
                StunServer {
                    host: "stun.l.google.com".into(),
                    port: 19302,
                },
                StunServer {
                    host: "stun.l.google.com".into(),
                    port: 19305,
                },
                StunServer {
                    host: "stun1.l.google.com".into(),
                    port: 19302,
                },
            ],
            attempts: 3,
            retry_interval: Duration::from_millis(500),
            server_timeout: Duration::from_secs(5),
        }
    }
}
impl StunConfig {
    pub fn validate(&self) -> Result<()> {
        if self.servers.len() > 8
            || self
                .servers
                .iter()
                .any(|s| s.host.is_empty() || s.host.len() > 253 || s.port == 0)
            || !(1..=5).contains(&self.attempts)
            || self.retry_interval.is_zero()
            || self.retry_interval > Duration::from_secs(2)
            || self.server_timeout.is_zero()
            || self.server_timeout > Duration::from_secs(10)
        {
            return Err(RemoteError::Config("STUN预算"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy)]
pub struct MappingSample {
    pub server: SocketAddr,
    pub mapped: SocketAddr,
    pub ordinal: usize,
}
#[derive(Debug, Default, Clone)]
pub struct StunObservation {
    pub samples: Vec<MappingSample>,
    pub failed: usize,
    pub discarded: usize,
}
pub async fn resolve(
    server: &StunServer,
    ipv4: bool,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<SocketAddr> {
    bounded(
        async {
            tokio::net::lookup_host((server.host.as_str(), server.port))
                .await?
                .find(|a| a.is_ipv4() == ipv4 && super::usable(*a))
                .ok_or(RemoteError::Invalid("STUN服务器地址族"))
        },
        deadline,
        token,
    )
    .await
}
pub async fn observe(
    socket: &UdpSocket,
    config: &StunConfig,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<StunObservation> {
    config.validate()?;
    let ipv4 = socket.local_addr()?.is_ipv4();
    let mut observation = StunObservation::default();
    for (ordinal, server) in config.servers.iter().enumerate() {
        check(deadline, token)?;
        let end = deadline.min(Instant::now() + config.server_timeout);
        let result = async {
            let server = resolve(server, ipv4, end, token).await?;
            if observation.samples.iter().any(|s| s.server == server) {
                return Ok(None);
            }
            let mapped = query(
                socket,
                server,
                config,
                end,
                token,
                &mut observation.discarded,
            )
            .await?;
            Ok(Some(MappingSample {
                server,
                mapped,
                ordinal,
            }))
        }
        .await;
        match result {
            Ok(Some(sample)) => observation.samples.push(sample),
            Ok(None) => {}
            Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
            Err(_) => {
                check(deadline, token)?;
                observation.failed += 1;
            }
        }
    }
    Ok(observation)
}
async fn query(
    socket: &UdpSocket,
    server: SocketAddr,
    config: &StunConfig,
    deadline: Instant,
    token: &CancellationToken,
    discarded: &mut usize,
) -> Result<SocketAddr> {
    let mut transaction = [0; 12];
    getrandom::getrandom(&mut transaction).map_err(|_| RemoteError::Config("STUN随机源"))?;
    let request = binding_request(transaction);
    let mut bytes = [0; MAX_RESPONSE + 1];
    let mut count = 0;
    for attempt in 0..config.attempts {
        bounded(
            async {
                socket.send_to(&request, server).await?;
                Ok(())
            },
            deadline,
            token,
        )
        .await?;
        let end = deadline.min(Instant::now() + config.retry_interval * (1u32 << attempt));
        loop {
            check(deadline, token)?;
            let result = bounded(
                async { Ok(socket.recv_from(&mut bytes).await?) },
                end,
                token,
            )
            .await;
            let (size, source) = match result {
                Err(RemoteError::Timeout(_)) => break,
                other => other?,
            };
            count += 1;
            if count > 4096 {
                return Err(RemoteError::ReceiveWindow);
            }
            if source == server {
                if let Ok(mapped) = binding_response(&bytes[..size], transaction) {
                    if mapped.is_ipv4() == socket.local_addr()?.is_ipv4() {
                        return Ok(mapped);
                    }
                }
            }
            *discarded += 1;
        }
    }
    Err(RemoteError::Timeout("STUN映射"))
}
