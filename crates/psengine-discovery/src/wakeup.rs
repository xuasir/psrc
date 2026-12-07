//! 单向 DDP 唤醒提交；协议规格见 docs/protocol/discovery.md。

use crate::config::validate_target;
use crate::scanner::{bind_socket, send_packet};
use crate::{encode_wakeup_packet, DiscoveryTarget, HostDiscoveryError, WakeupCredential};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct WakeupRequest {
    pub target: DiscoveryTarget,
    pub credential: WakeupCredential,
}

/// 仅表示本地 UDP 提交；就绪状态由发现响应确认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeupReceipt {
    pub destination: SocketAddr,
    pub bytes_sent: usize,
}

pub fn send_wakeup(request: &WakeupRequest) -> Result<WakeupReceipt, HostDiscoveryError> {
    let bind_ip = match request.target.address.ip() {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    send_wakeup_from(SocketAddr::new(bind_ip, 0), request)
}

pub fn send_wakeup_from(
    bind_address: SocketAddr,
    request: &WakeupRequest,
) -> Result<WakeupReceipt, HostDiscoveryError> {
    validate_target(bind_address, request.target.address)?;
    let socket = bind_socket(bind_address)?;
    socket
        .set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(|error| HostDiscoveryError::Network(error.to_string()))?;
    let packet = encode_wakeup_packet(request.target.protocol, request.credential);
    let bytes_sent = send_packet(&socket, &packet, request.target.address)?;
    Ok(WakeupReceipt {
        destination: request.target.address,
        bytes_sent,
    })
}
