use crate::parse_ddp_response_payload;
use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum HostDiscoveryError {
    #[error("network error: {0}")]
    Network(String),
    #[error("parse error: {0}")]
    Parse(String),
}

pub trait HostDiscoveryScanner: Send + Sync {
    fn scan(&self, tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError>;
}

#[derive(Debug, Clone, Copy)]
pub struct StubAlternatingHostDiscoveryScanner;

impl StubAlternatingHostDiscoveryScanner {
    fn build_scan_result(tick: u64) -> Vec<app_core::DiscoveredHostDraft> {
        let now = chrono::Utc::now().to_rfc3339();
        let mut hosts = vec![
            app_core::DiscoveredHostDraft {
                id: "ps5-living-room".to_string(),
                name: "Living Room PS5".to_string(),
                address: "192.168.50.28".to_string(),
                platform: app_core::HostPlatform::Ps5,
                state: app_core::HostConnectionState::Ready,
                capabilities: vec![
                    app_core::HostCapability::LocalNetwork,
                    app_core::HostCapability::Streaming,
                    app_core::HostCapability::Registration,
                ],
                labels: vec!["home".to_string(), "stub-scan".to_string()],
                note: Some("stub discovery scanner result".to_string()),
                seen_at: now.clone(),
            },
            app_core::DiscoveredHostDraft {
                id: "ps4-bedroom".to_string(),
                name: "Bedroom PS4 Pro".to_string(),
                address: "192.168.50.31".to_string(),
                platform: app_core::HostPlatform::Ps4,
                state: app_core::HostConnectionState::Standby,
                capabilities: vec![
                    app_core::HostCapability::LocalNetwork,
                    app_core::HostCapability::Registration,
                ],
                labels: vec!["secondary".to_string(), "stub-scan".to_string()],
                note: Some("stub discovery scanner result".to_string()),
                seen_at: now,
            },
        ];
        if tick % 2 == 1 {
            let _ = hosts.pop();
        }
        hosts
    }
}

impl HostDiscoveryScanner for StubAlternatingHostDiscoveryScanner {
    fn scan(&self, tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        Ok(Self::build_scan_result(tick))
    }
}

#[derive(Debug, Clone)]
pub struct LanBroadcastHostDiscoveryScanner {
    bind_addr: SocketAddr,
    target_addr: SocketAddr,
    timeout: Duration,
    max_packets: usize,
    probe_payload: Vec<u8>,
}

impl LanBroadcastHostDiscoveryScanner {
    pub fn from_env() -> Self {
        let bind_addr = std::env::var("PSRC_DISCOVERY_BIND_ADDR")
            .ok()
            .and_then(|value| value.parse::<SocketAddr>().ok())
            .unwrap_or_else(|| "0.0.0.0:0".parse().expect("static bind addr must parse"));
        let target_addr = std::env::var("PSRC_DISCOVERY_TARGET_ADDR")
            .ok()
            .and_then(|value| value.parse::<SocketAddr>().ok())
            .unwrap_or_else(|| {
                "255.255.255.255:987"
                    .parse()
                    .expect("static target addr must parse")
            });
        let timeout_ms = std::env::var("PSRC_DISCOVERY_TIMEOUT_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(800);
        let max_packets = std::env::var("PSRC_DISCOVERY_MAX_PACKETS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(32);
        let probe_payload = std::env::var("PSRC_DISCOVERY_PROBE_PAYLOAD")
            .ok()
            .unwrap_or_else(|| {
                "SRCH * HTTP/1.1\r\ndevice-discovery-protocol-version:00030010\r\n\r\n".to_string()
            })
            .into_bytes();

        Self {
            bind_addr,
            target_addr,
            timeout: Duration::from_millis(timeout_ms),
            max_packets,
            probe_payload,
        }
    }
}

impl HostDiscoveryScanner for LanBroadcastHostDiscoveryScanner {
    fn scan(&self, _tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        let socket = UdpSocket::bind(self.bind_addr).map_err(|error| {
            HostDiscoveryError::Network(format!("bind {} failed: {error}", self.bind_addr))
        })?;
        socket.set_broadcast(true).map_err(|error| {
            HostDiscoveryError::Network(format!("set_broadcast failed: {error}"))
        })?;
        socket
            .set_read_timeout(Some(self.timeout))
            .map_err(|error| {
                HostDiscoveryError::Network(format!("set_read_timeout failed: {error}"))
            })?;
        socket
            .send_to(&self.probe_payload, self.target_addr)
            .map_err(|error| {
                HostDiscoveryError::Network(format!(
                    "send discovery probe to {} failed: {error}",
                    self.target_addr
                ))
            })?;

        let started_at = Instant::now();
        let mut hosts_by_id: HashMap<String, app_core::DiscoveredHostDraft> = HashMap::new();
        let mut packets = 0usize;

        while packets < self.max_packets && started_at.elapsed() <= self.timeout {
            let mut buf = [0u8; 2048];
            match socket.recv_from(&mut buf) {
                Ok((len, source)) => {
                    packets = packets.saturating_add(1);
                    let payload = &buf[..len];
                    if let Ok(host) = parse_ddp_response_payload(payload, source.ip()) {
                        hosts_by_id.insert(host.id.clone(), host);
                    }
                }
                Err(error) => {
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) {
                        break;
                    }
                    return Err(HostDiscoveryError::Network(format!(
                        "recv_from failed: {error}"
                    )));
                }
            }
        }

        Ok(hosts_by_id.into_values().collect())
    }
}
