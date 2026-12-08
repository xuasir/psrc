//! 样本置信度与有界端口预测，规格见 docs/protocol/holepunch.md。
use super::stun::MappingSample;
use std::net::{IpAddr, SocketAddr};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortAllocation {
    Unknown,
    Stable,
    Incremental(i32),
    Random,
}
pub fn allocation(samples: &[MappingSample]) -> PortAllocation {
    if samples.len() < 2 {
        return PortAllocation::Unknown;
    }
    // 只使用独立、按采样顺序取得的同族有效端点形成置信度。
    for (index, sample) in samples.iter().enumerate() {
        if !usable(sample.server)
            || !usable(sample.mapped)
            || sample.server.is_ipv4() != sample.mapped.is_ipv4()
            || samples[..index]
                .iter()
                .any(|old| old.server == sample.server)
            || index > 0 && sample.ordinal <= samples[index - 1].ordinal
        {
            return PortAllocation::Unknown;
        }
    }
    if samples
        .iter()
        .any(|s| s.mapped.ip() != samples[0].mapped.ip())
    {
        return PortAllocation::Random;
    }
    if samples.iter().all(|s| s.mapped == samples[0].mapped) {
        return PortAllocation::Stable;
    }
    if samples.len() < 3 {
        return PortAllocation::Unknown;
    }
    let mut increment = None;
    for pair in samples.windows(2) {
        let Some(gap) = pair[1].ordinal.checked_sub(pair[0].ordinal) else {
            return PortAllocation::Unknown;
        };
        // usize 编号在宽整数域参与整除，保留跨缺失样本的完整间隔。
        let gap = gap as i128;
        let delta = pair[1].mapped.port() as i128 - pair[0].mapped.port() as i128;
        if gap == 0 || delta.abs() >= 32768 || delta % gap != 0 {
            return PortAllocation::Unknown;
        }
        let delta = (delta / gap) as i32;
        if increment.is_some_and(|i| i != delta) {
            return PortAllocation::Random;
        }
        increment = Some(delta);
    }
    match increment {
        Some(0) => PortAllocation::Stable,
        Some(delta) => PortAllocation::Incremental(delta),
        None => PortAllocation::Unknown,
    }
}
pub fn predicted_ports(
    last: SocketAddr,
    allocation: PortAllocation,
    count: usize,
) -> Vec<SocketAddr> {
    let PortAllocation::Incremental(step) = allocation else {
        return vec![];
    };
    (1..=count.min(16))
        .filter_map(|n| {
            let port = last.port() as i64 + step as i64 * n as i64;
            (1024..=65535)
                .contains(&port)
                .then(|| SocketAddr::new(last.ip(), port as u16))
        })
        .collect()
}
pub(crate) fn needs_port_guessing(
    local: SocketAddr,
    mapped: SocketAddr,
    allocation: PortAllocation,
    force: bool,
    public_mapping: bool,
) -> bool {
    local.is_ipv4()
        && mapped.is_ipv4()
        && usable(mapped)
        && !public_mapping
        && (allocation == PortAllocation::Random
            || force
                && matches!(allocation, PortAllocation::Stable | PortAllocation::Unknown)
                && local.port() != mapped.port())
}
pub fn neighboring_ports(base: SocketAddr, count: usize) -> Vec<SocketAddr> {
    // 以实测端口为中心交替向两侧公告；循环保持在非特权端口范围。
    (0..count.min(crate::signaling::MAX_CANDIDATES - 2))
        .map(|index| {
            let delta = if index % 2 == 1 {
                (index as i64 + 1) / 2
            } else {
                -(index as i64 / 2)
            };
            let port = (base.port() as i64 - 1024 + delta).rem_euclid(64512) + 1024;
            SocketAddr::new(base.ip(), port as u16)
        })
        .collect()
}
pub(crate) fn usable(address: SocketAddr) -> bool {
    address.port() != 0
        && !address.ip().is_unspecified()
        && !address.ip().is_multicast()
        && match address.ip() {
            IpAddr::V4(ip) => ip.octets()[0] != 0 && ip.octets()[0] < 224 && !ip.is_broadcast(),
            IpAddr::V6(_) => true,
        }
}
pub(crate) fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}
