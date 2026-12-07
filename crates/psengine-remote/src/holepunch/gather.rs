//! 真实接口socket与候选收集，规格见 docs/protocol/holepunch.md。
use super::*;
use crate::signaling::{Candidate, CandidateKind, ConnectionDescription};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Instant,
};
use tokio::net::UdpSocket;
use zeroize::Zeroizing;
#[derive(Debug, Default, Clone)]
pub struct PreparationStats {
    pub stun_failed: usize,
    pub discarded: usize,
    pub mapping_failed: usize,
    pub sockets: usize,
    pub allocation: Vec<PortAllocation>,
}
pub(crate) struct Lane {
    pub socket: UdpSocket,
    pub local: SocketAddr,
    pub public: Option<SocketAddr>,
    pub mapping: Option<MappingLease>,
}
pub struct PreparedCandidates {
    pub(crate) lanes: Vec<Lane>,
    pub(crate) identity: ProbeIdentity,
    description: ConnectionDescription,
    pub stats: PreparationStats,
}
impl PreparedCandidates {
    pub fn description(&self) -> ConnectionDescription {
        self.description.clone()
    }
    pub async fn prepare_routes(
        identity: ProbeIdentity,
        config: &HolePunchConfig,
        mapping: Option<Arc<dyn PortMappingProvider>>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        config.validate()?;
        let mut addresses = Vec::new();
        for ipv4 in [true, false] {
            for server in &config.stun.servers {
                let end = deadline.min(Instant::now() + config.stun.server_timeout);
                let result = async {
                    let remote = stun::resolve(server, ipv4, end, token).await?;
                    let socket = UdpSocket::bind(if ipv4 { "0.0.0.0:0" } else { "[::]:0" }).await?;
                    socket.connect(remote).await?;
                    Ok(socket.local_addr()?.ip())
                }
                .await;
                match result {
                    Ok(address) => {
                        addresses.push(address);
                        break;
                    }
                    Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
                    Err(_) => {
                        check(deadline, token)?;
                    }
                }
            }
        }
        if addresses.is_empty() {
            return Err(RemoteError::Config("远程出口地址"));
        }
        Self::prepare(identity, addresses, config, mapping, deadline, token).await
    }
    pub async fn prepare(
        identity: ProbeIdentity,
        addresses: Vec<IpAddr>,
        config: &HolePunchConfig,
        mapping: Option<Arc<dyn PortMappingProvider>>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        config.validate()?;
        check(deadline, token)?;
        let mut addresses_unique = Vec::new();
        for address in addresses {
            if !usable(SocketAddr::new(address, 1)) {
                return Err(RemoteError::Config("真实接口地址"));
            }
            if !addresses_unique.contains(&address) {
                addresses_unique.push(address);
            }
        }
        if addresses_unique.is_empty() || addresses_unique.len() > config.max_sockets {
            return Err(RemoteError::Config("接口socket预算"));
        }
        let mut lanes = Vec::new();
        let mut stats = PreparationStats::default();
        let result = async {
            let mut candidates = Vec::new();
            let mut random_interfaces = Vec::new();
            for address in addresses_unique {
                let (lane, observation) = gather_lane(
                    address,
                    mapping.clone(),
                    config,
                    deadline,
                    token,
                    &mut stats,
                )
                .await?;
                let allocation = allocation(&observation.samples);
                stats.allocation.push(allocation);
                add_candidates(&lane, &observation, allocation, config, &mut candidates);
                if allocation == PortAllocation::Random {
                    random_interfaces.push(address);
                }
                lanes.push(lane);
            }
            // 随机分配时保留少量额外绑定端口，候选与实际发送socket严格对应。
            for address in random_interfaces
                .into_iter()
                .cycle()
                .take(config.max_sockets - lanes.len())
            {
                if candidates.len() + 2 > crate::signaling::MAX_CANDIDATES {
                    break;
                }
                let mut extra = config.clone();
                extra.stun.servers.truncate(1);
                let (lane, observation) =
                    gather_lane(address, None, &extra, deadline, token, &mut stats).await?;
                add_candidates(
                    &lane,
                    &observation,
                    PortAllocation::Unknown,
                    &extra,
                    &mut candidates,
                );
                lanes.push(lane);
            }
            if candidates.len() > crate::signaling::MAX_CANDIDATES {
                return Err(RemoteError::Config("公告候选预算"));
            }
            stats.sockets = lanes.len();
            let description = ConnectionDescription {
                sid: identity.sid,
                peer_sid: 0,
                key: Zeroizing::new([0; 16]),
                nat_type: 2,
                candidates,
                route_mac: None,
                peer: None,
                hashed_id: identity.hashed_id.clone(),
            };
            description.validate()?;
            Ok(description)
        }
        .await;
        match result {
            Ok(description) => Ok(Self {
                lanes,
                identity,
                description,
                stats,
            }),
            Err(error) => {
                release_lanes(&mut lanes, None).await?;
                Err(error)
            }
        }
    }
    pub async fn close(mut self) -> Result<()> {
        let result = release_lanes(&mut self.lanes, None).await;
        self.lanes.clear();
        result
    }
}
// 所有端口并行做有限释放，最多一个删除预算后返回可观测结果。
pub(crate) async fn release_lanes(lanes: &mut [Lane], keep: Option<usize>) -> Result<()> {
    let results = futures_util::future::join_all(
        lanes
            .iter_mut()
            .enumerate()
            .filter(|(index, _)| Some(*index) != keep)
            .filter_map(|(_, lane)| lane.mapping.as_mut().map(MappingLease::release)),
    )
    .await;
    results
        .into_iter()
        .find_map(Result::err)
        .map_or(Ok(()), Err)
}

async fn gather_lane(
    address: IpAddr,
    mapping: Option<Arc<dyn PortMappingProvider>>,
    config: &HolePunchConfig,
    deadline: Instant,
    token: &CancellationToken,
    stats: &mut PreparationStats,
) -> Result<(Lane, stun::StunObservation)> {
    let socket = bounded(
        async { Ok(UdpSocket::bind(SocketAddr::new(address, 0)).await?) },
        deadline,
        token,
    )
    .await?;
    let local = socket.local_addr()?;
    let mut mapping = if local.is_ipv4() {
        if let Some(provider) = mapping {
            match MappingLease::acquire(provider, local, deadline, token).await {
                Ok(lease) => Some(lease),
                Err(error @ (RemoteError::Cancelled | RemoteError::MappingCleanup { .. })) => {
                    return Err(error)
                }
                Err(_) => {
                    check(deadline, token)?;
                    stats.mapping_failed += 1;
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };
    let observation = match stun::observe(&socket, &config.stun, deadline, token).await {
        Ok(observation) => observation,
        Err(error) => {
            if let Some(lease) = &mut mapping {
                lease.release().await?;
            }
            return Err(error);
        }
    };
    stats.stun_failed += observation.failed;
    stats.discarded += observation.discarded;
    let public = mapping
        .as_ref()
        .map(MappingLease::external)
        .or_else(|| observation.samples.last().map(|s| s.mapped));
    Ok((
        Lane {
            socket,
            local,
            public,
            mapping,
        },
        observation,
    ))
}
fn add_candidates(
    lane: &Lane,
    observation: &stun::StunObservation,
    allocation: PortAllocation,
    config: &HolePunchConfig,
    candidates: &mut Vec<Candidate>,
) {
    let mut append = |kind, address| {
        if let Some(existing) = candidates.iter_mut().find(|c| c.address == address) {
            // 直连公网接口的STUN地址与LOCAL相同，保留真实绑定角色用于证明校验。
            if kind == CandidateKind::Local {
                existing.kind = CandidateKind::Local;
            }
        } else {
            candidates.push(Candidate {
                kind,
                address,
                mapped: SocketAddr::new(
                    if address.is_ipv4() {
                        IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
                    } else {
                        IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED)
                    },
                    0,
                ),
            });
        }
    };
    for sample in &observation.samples {
        append(CandidateKind::Stun, sample.mapped);
    }
    if let Some(sample) = observation.samples.last() {
        for address in predicted_ports(sample.mapped, allocation, config.predictions) {
            append(CandidateKind::Stun, address);
        }
    }
    if let Some(lease) = &lane.mapping {
        append(CandidateKind::Static, lease.external());
    }
    append(CandidateKind::Local, lane.local);
}
