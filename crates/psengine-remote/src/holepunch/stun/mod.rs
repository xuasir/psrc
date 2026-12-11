//! 同socket多服务器映射观察，规格见 docs/protocol/holepunch.md。
mod discovery;
mod wire;
use super::{bounded, check};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
pub use discovery::with_discovery;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
pub use wire::*;
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub observation_timeout: Duration,
    pub max_samples: usize,
    pub discovery_url: Option<String>,
}
impl Default for StunConfig {
    fn default() -> Self {
        Self {
            servers: [
                ("stun.moonlight-stream.org", 3478),
                ("stun.miwifi.com", 3478),
                ("stun.chat.bilibili.com", 3478),
                ("stun.qq.com", 3478),
                ("stun.cloudflare.com", 3478),
            ]
            .into_iter()
            .map(|(host, port)| StunServer {
                host: host.into(),
                port,
            })
            .chain((0..5).flat_map(|index| {
                [19302, 19305].map(move |port| StunServer {
                    host: if index == 0 {
                        "stun.l.google.com".into()
                    } else {
                        format!("stun{index}.l.google.com")
                    },
                    port,
                })
            }))
            .collect(),
            attempts: 3,
            retry_interval: Duration::from_millis(500),
            server_timeout: Duration::from_secs(5),
            observation_timeout: Duration::from_secs(10),
            max_samples: 4,
            discovery_url: Some("https://raw.githubusercontent.com/pradt2/always-online-stun/master/valid_hosts.txt".into()),
        }
    }
}
impl StunConfig {
    pub fn validate(&self) -> Result<()> {
        if self.servers.len() > 32
            || self
                .servers
                .iter()
                .any(|s| s.host.is_empty() || s.host.len() > 253 || s.port == 0)
            || !(1..=5).contains(&self.attempts)
            || self.retry_interval.is_zero()
            || self.retry_interval > Duration::from_secs(2)
            || self.server_timeout.is_zero()
            || self.server_timeout > Duration::from_secs(10)
            || self.observation_timeout.is_zero()
            || self.observation_timeout > Duration::from_secs(30)
            || !(1..=8).contains(&self.max_samples)
        {
            return Err(RemoteError::Config("STUN预算"));
        }
        if let Some(url) = &self.discovery_url {
            discovery::validate_url(url)?;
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
    let observation_end = deadline.min(Instant::now() + config.observation_timeout);
    for (ordinal, server) in config.servers.iter().enumerate() {
        check(deadline, token)?;
        if Instant::now() >= observation_end || observation.samples.len() >= config.max_samples {
            break;
        }
        // 为后续节点保留采样时间，在线节点失联时仍能轮到内置回退。
        let remaining = observation_end.saturating_duration_since(Instant::now());
        let slice = remaining / (config.servers.len() - ordinal) as u32;
        let end = observation_end.min(Instant::now() + config.server_timeout.min(slice));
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
