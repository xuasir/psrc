//! 唤醒后对既定地址做单播 DDP 确认，移动与桌面使用同一就绪事实。
use crate::{
    DdpPowerState, DiscoveryCancellation, DiscoveryConfig, DiscoveryProtocol, DiscoveryTarget,
    HostDiscoveryError, LanBroadcastHostDiscoveryScanner,
};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    time::Duration,
};

pub fn probe_ready(
    address: &app_core::HostAddress,
    protocol: DiscoveryProtocol,
    cancellation: &DiscoveryCancellation,
) -> Result<bool, HostDiscoveryError> {
    probe_power_state(address, protocol, cancellation).map(|state| state == DdpPowerState::Ready)
}
pub fn probe_power_state(
    address: &app_core::HostAddress,
    protocol: DiscoveryProtocol,
    cancellation: &DiscoveryCancellation,
) -> Result<DdpPowerState, HostDiscoveryError> {
    if cancellation.is_cancelled() {
        return Err(HostDiscoveryError::Cancelled);
    }
    let targets = (address.as_str(), protocol.port())
        .to_socket_addrs()
        .map_err(|error| HostDiscoveryError::Network(error.to_string()))?
        .take(16)
        .map(|address| DiscoveryTarget::new(address, protocol))
        .collect::<Vec<_>>();
    probe_power_state_targets(&targets, cancellation)
}
pub fn probe_ready_targets(
    targets: &[DiscoveryTarget],
    cancellation: &DiscoveryCancellation,
) -> Result<bool, HostDiscoveryError> {
    probe_power_state_targets(targets, cancellation).map(|state| state == DdpPowerState::Ready)
}
pub(crate) fn probe_power_state_targets(
    targets: &[DiscoveryTarget],
    cancellation: &DiscoveryCancellation,
) -> Result<DdpPowerState, HostDiscoveryError> {
    if targets.is_empty() || targets.len() > 16 {
        return Err(HostDiscoveryError::InvalidConfig(
            "就绪确认需要 1–16 个明确目标".into(),
        ));
    }
    let mut power = DdpPowerState::Unknown;
    for ipv6 in [false, true] {
        let endpoints = targets
            .iter()
            .filter(|target| target.address.is_ipv6() == ipv6)
            .cloned()
            .collect::<Vec<_>>();
        if endpoints.is_empty() {
            continue;
        }
        let scanner = LanBroadcastHostDiscoveryScanner::new(DiscoveryConfig {
            bind_address: SocketAddr::new(
                if ipv6 {
                    IpAddr::V6(Ipv6Addr::UNSPECIFIED)
                } else {
                    IpAddr::V4(Ipv4Addr::UNSPECIFIED)
                },
                0,
            ),
            targets: endpoints.clone(),
            timeout: Duration::from_millis(400),
            max_packets: 16,
        })?;
        let facts = scanner.scan_responses(cancellation)?;
        if facts.iter().any(|fact| {
            fact.power_state == DdpPowerState::Ready
                && endpoints
                    .iter()
                    .any(|target| target.address.ip() == fact.address)
        }) {
            return Ok(DdpPowerState::Ready);
        }
        if facts.iter().any(|fact| {
            fact.power_state == DdpPowerState::Standby
                && endpoints
                    .iter()
                    .any(|target| target.address.ip() == fact.address)
        }) {
            power = DdpPowerState::Standby;
        }
    }
    Ok(power)
}
