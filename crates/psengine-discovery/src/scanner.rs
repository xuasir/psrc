//! 有界 DDP 网络扫描；协议规格见 docs/protocol/discovery.md。

use crate::{encode_search_packet, DdpHost, DiscoveryConfig};
use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug, thiserror::Error)]
pub enum HostDiscoveryError {
    #[error("network error: {0}")]
    Network(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("invalid discovery configuration: {0}")]
    InvalidConfig(String),
    #[error("invalid wakeup registration credential")]
    InvalidCredential,
    #[error("discovery cancelled")]
    Cancelled,
}

pub trait HostDiscoveryScanner: Send + Sync {
    fn scan(&self, tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError>;

    fn scan_cancellable(
        &self,
        tick: u64,
        cancellation: &DiscoveryCancellation,
    ) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        check_cancellation(cancellation)?;
        let hosts = self.scan(tick)?;
        check_cancellation(cancellation)?;
        Ok(hosts)
    }
}

pub type DiscoveryCancellation = app_core::CancellationToken;

fn check_cancellation(cancellation: &DiscoveryCancellation) -> Result<(), HostDiscoveryError> {
    if cancellation.is_cancelled() {
        Err(HostDiscoveryError::Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct LanBroadcastHostDiscoveryScanner {
    config: DiscoveryConfig,
}

impl LanBroadcastHostDiscoveryScanner {
    pub fn new(config: DiscoveryConfig) -> Result<Self, HostDiscoveryError> {
        config.validate()?;
        Ok(Self { config })
    }

    pub fn scan_responses(
        &self,
        cancellation: &DiscoveryCancellation,
    ) -> Result<Vec<DdpHost>, HostDiscoveryError> {
        check_cancellation(cancellation)?;
        let deadline = Instant::now() + self.config.timeout;
        let socket = bind_socket(self.config.bind_address)?;
        socket
            .set_write_timeout(Some(CANCEL_POLL_INTERVAL))
            .map_err(network_error)?;
        for target in &self.config.targets {
            check_cancellation(cancellation)?;
            if Instant::now() >= deadline {
                return Ok(Vec::new());
            }
            send_packet(
                &socket,
                &encode_search_packet(target.protocol),
                target.address,
            )?;
        }

        let mut hosts = BTreeMap::new();
        let mut received = 0;
        // 多一个字节用于识别被截断或超长的数据报。
        let mut buffer = [0u8; crate::MAX_DDP_RESPONSE_BYTES + 1];
        while received < self.config.max_packets {
            check_cancellation(cancellation)?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            socket
                .set_read_timeout(Some(remaining.min(CANCEL_POLL_INTERVAL)))
                .map_err(network_error)?;
            match socket.recv_from(&mut buffer) {
                Ok((length, source)) => {
                    received += 1;
                    if let Ok(host) = crate::parse_ddp_response_from(&buffer[..length], source) {
                        hosts.insert(host.host_id.clone(), host);
                    }
                }
                // Windows 的超长 UDP 数据报以 WSAEMSGSIZE 返回，同样计入接收上限。
                Err(error) if cfg!(windows) && error.raw_os_error() == Some(10040) => {
                    received += 1;
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(network_error(error)),
            }
        }
        check_cancellation(cancellation)?;
        Ok(hosts.into_values().collect())
    }

    pub fn scan_with_cancellation(
        &self,
        cancellation: &DiscoveryCancellation,
    ) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        let responses = self.scan_responses(cancellation)?;
        let seen_at = chrono::Utc::now().to_rfc3339();
        Ok(responses
            .into_iter()
            .map(|host| host.to_host_draft(seen_at.clone()))
            .collect())
    }
}

impl HostDiscoveryScanner for LanBroadcastHostDiscoveryScanner {
    fn scan(&self, _tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        self.scan_with_cancellation(&DiscoveryCancellation::default())
    }

    fn scan_cancellable(
        &self,
        _tick: u64,
        cancellation: &DiscoveryCancellation,
    ) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        self.scan_with_cancellation(cancellation)
    }
}

pub(crate) fn bind_socket(address: SocketAddr) -> Result<UdpSocket, HostDiscoveryError> {
    let socket = UdpSocket::bind(address).map_err(network_error)?;
    if address.is_ipv4() {
        socket.set_broadcast(true).map_err(network_error)?;
    }
    Ok(socket)
}

pub(crate) fn send_packet(
    socket: &UdpSocket,
    packet: &[u8],
    address: SocketAddr,
) -> Result<usize, HostDiscoveryError> {
    let sent = socket.send_to(packet, address).map_err(network_error)?;
    if sent != packet.len() {
        return Err(HostDiscoveryError::Network(
            "incomplete UDP datagram submission".to_string(),
        ));
    }
    Ok(sent)
}

fn network_error(error: std::io::Error) -> HostDiscoveryError {
    HostDiscoveryError::Network(error.to_string())
}
