//! DDP 扫描资源与目标配置；协议规格见 docs/protocol/discovery.md。

use crate::{DiscoveryProtocol, HostDiscoveryError};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscoveryTarget {
    pub address: SocketAddr,
    pub protocol: DiscoveryProtocol,
}

impl DiscoveryTarget {
    pub fn new(address: SocketAddr, protocol: DiscoveryProtocol) -> Self {
        Self { address, protocol }
    }

    pub fn broadcast(protocol: DiscoveryProtocol) -> Self {
        Self::new(
            SocketAddr::from((Ipv4Addr::BROADCAST, protocol.port())),
            protocol,
        )
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    pub bind_address: SocketAddr,
    pub targets: Vec<DiscoveryTarget>,
    pub timeout: Duration,
    pub max_packets: usize,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            bind_address: SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            targets: vec![
                DiscoveryTarget::broadcast(DiscoveryProtocol::Ps4),
                DiscoveryTarget::broadcast(DiscoveryProtocol::Ps5),
            ],
            timeout: Duration::from_millis(800),
            max_packets: 32,
        }
    }
}

impl DiscoveryConfig {
    pub(crate) fn validate(&self) -> Result<(), HostDiscoveryError> {
        if self.targets.is_empty() || self.targets.len() > 64 {
            return Err(HostDiscoveryError::InvalidConfig(
                "discovery requires 1..=64 targets".to_string(),
            ));
        }
        if self.timeout.is_zero() || self.timeout > Duration::from_secs(60) {
            return Err(HostDiscoveryError::InvalidConfig(
                "discovery timeout must be within (0, 60s]".to_string(),
            ));
        }
        if self.max_packets == 0 || self.max_packets > 4096 {
            return Err(HostDiscoveryError::InvalidConfig(
                "discovery packet limit must be within 1..=4096".to_string(),
            ));
        }
        for target in &self.targets {
            validate_target(self.bind_address, target.address)?;
        }
        Ok(())
    }
}

pub(crate) fn validate_target(
    bind_address: SocketAddr,
    target_address: SocketAddr,
) -> Result<(), HostDiscoveryError> {
    if bind_address.is_ipv4() != target_address.is_ipv4() {
        return Err(HostDiscoveryError::InvalidConfig(
            "bind and target address families must match".to_string(),
        ));
    }
    if target_address.port() == 0 || target_address.ip().is_unspecified() {
        return Err(HostDiscoveryError::InvalidConfig(
            "target requires a destination address and nonzero port".to_string(),
        ));
    }
    Ok(())
}
