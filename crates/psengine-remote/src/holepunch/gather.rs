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
    pub probe_sockets: usize,
    pub socket_failed: usize,
    pub port_guessing: bool,
    pub allocation: Vec<PortAllocation>,
}
pub(crate) struct Lane {
    pub socket: UdpSocket,
    pub local: SocketAddr,
    pub public: Option<SocketAddr>,
    pub mapping: Option<MappingLease>,
    pub announced_local: SocketAddr,
    pub probe_ttl: Option<u32>,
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
    pub fn local_addresses(&self) -> impl Iterator<Item = SocketAddr> + '_ {
        self.lanes.iter().map(|lane| lane.local)
    }
    pub async fn prepare_routes(
        identity: ProbeIdentity,
        config: &HolePunchConfig,
        mapping: Option<Arc<dyn PortMappingProvider>>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        config.validate()?;
        let mut effective = config.clone();
        effective.stun = stun::with_discovery(&config.stun, deadline, token).await?;
        let config = &effective;
        let mut addresses = Vec::new();
        let route_end = deadline.min(Instant::now() + Duration::from_secs(4));
        // 与参考实现一致默认优先走 IPv4；仅在无 IPv4 出口（如纯 IPv6/NAT64）时回退探测 IPv6，
        // 避免双栈移动网络多耗 10 秒 IPv6 STUN 超时并向 PSN/PS5 发送不兼容的 IPv6 候选。
        for ipv4 in [true, false] {
            if !ipv4 && !addresses.is_empty() {
                break;
            }
            let family_end = route_end.min(Instant::now() + Duration::from_secs(2));
            for server in &config.stun.servers {
                check(deadline, token)?;
                if Instant::now() >= family_end {
                    break;
                }
                let end = family_end.min(Instant::now() + config.stun.server_timeout);
                let result = bounded(
                    async {
                        let remote = stun::resolve(server, ipv4, end, token).await?;
                        let socket =
                            UdpSocket::bind(if ipv4 { "0.0.0.0:0" } else { "[::]:0" }).await?;
                        socket.connect(remote).await?;
                        Ok(socket.local_addr()?.ip())
                    },
                    end,
                    token,
                )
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
        let mut effective = config.clone();
        effective.stun = stun::with_discovery(&config.stun, deadline, token).await?;
        let config = &effective;
        let mut addresses_unique = Vec::new();
        for address in addresses {
            if !usable(SocketAddr::new(address, 1)) {
                return Err(RemoteError::Config("真实接口地址"));
            }
            if !addresses_unique.contains(&address) {
                addresses_unique.push(address);
            }
        }
        if addresses_unique.is_empty() || addresses_unique.len() > config.max_sockets.min(16) {
            return Err(RemoteError::Config("接口socket预算"));
        }
        let mut lanes = Vec::new();
        let mut stats = PreparationStats::default();
        let result = async {
            let mut candidates = Vec::new();
            let mut random_interfaces = Vec::new();
            let mut guesses = Vec::new();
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
                add_candidates(&lane, &observation, &mut candidates);
                if let Some(sample) = observation.samples.last() {
                    let public_mapping = lane.mapping.as_ref().is_some_and(|lease| {
                        !local_ip(lease.external().ip())
                            && lease.external().ip() == sample.mapped.ip()
                    });
                    if needs_port_guessing(
                        lane.local,
                        sample.mapped,
                        allocation,
                        config.force_port_guessing,
                        public_mapping,
                    ) {
                        random_interfaces.push(lanes.len());
                        guesses.extend(neighboring_ports(sample.mapped, config.port_guesses));
                    } else {
                        guesses.extend(predicted_ports(
                            sample.mapped,
                            allocation,
                            config.predictions,
                        ));
                    }
                }
                lanes.push(lane);
            }
            if candidates.len() > crate::signaling::MAX_CANDIDATES {
                return Err(RemoteError::Config("公告候选预算"));
            }
            // 真实地址保留完整容量，邻近/递增猜测放在公告前部并按剩余容量截断。
            let remaining = crate::signaling::MAX_CANDIDATES - candidates.len();
            let mut preferred = Vec::new();
            let mut added = 0;
            for address in guesses {
                let existing = candidates
                    .iter()
                    .find(|candidate| candidate.address == address);
                if (existing.is_some() || added < remaining)
                    && !preferred
                        .iter()
                        .any(|candidate: &Candidate| candidate.address == address)
                {
                    let kind =
                        existing.map_or(CandidateKind::Stun, |candidate| candidate.kind.clone());
                    append_candidate(&mut preferred, kind, address);
                    added += usize::from(existing.is_none());
                }
            }
            for candidate in candidates {
                append_candidate(&mut preferred, candidate.kind, candidate.address);
            }
            let candidates = preferred;
            stats.port_guessing = !random_interfaces.is_empty();
            // 额外端口由同轮主接口锚定，只承担一次低 TTL NAT 探测。
            for primary in random_interfaces
                .into_iter()
                .cycle()
                .take(config.probe_sockets.min(config.max_sockets - lanes.len()))
            {
                check(deadline, token)?;
                let anchor = &lanes[primary];
                let socket = match UdpSocket::bind(SocketAddr::new(anchor.local.ip(), 0)).await {
                    Ok(socket) => socket,
                    Err(_) => {
                        stats.socket_failed += 1;
                        break;
                    }
                };
                let ttl = socket.ttl()?;
                socket.set_ttl(2)?;
                let lane = Lane {
                    local: socket.local_addr()?,
                    socket,
                    public: anchor.public,
                    mapping: None,
                    announced_local: anchor.local,
                    probe_ttl: Some(ttl),
                };
                lanes.push(lane);
                stats.probe_sockets += 1;
            }
            if candidates.len() > crate::signaling::MAX_CANDIDATES {
                return Err(RemoteError::Config("公告候选预算"));
            }
            stats.sockets = lanes.len();
            log::info!(
                "PSN候选准备：端口强化={} socket={} 额外探测={} 分配失败={} STUN失败={}",
                stats.port_guessing,
                stats.sockets,
                stats.probe_sockets,
                stats.socket_failed,
                stats.stun_failed
            );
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
            announced_local: local,
            probe_ttl: None,
        },
        observation,
    ))
}
fn add_candidates(
    lane: &Lane,
    observation: &stun::StunObservation,
    candidates: &mut Vec<Candidate>,
) {
    for sample in &observation.samples {
        append_candidate(candidates, CandidateKind::Stun, sample.mapped);
    }
    if let Some(lease) = &lane.mapping {
        append_candidate(candidates, CandidateKind::Static, lease.external());
    }
    append_candidate(candidates, CandidateKind::Local, lane.local);
}
fn append_candidate(candidates: &mut Vec<Candidate>, kind: CandidateKind, address: SocketAddr) {
    if let Some(existing) = candidates.iter_mut().find(|c| c.address == address) {
        // 直连公网接口的STUN地址与LOCAL相同，保留真实绑定角色用于证明校验。
        if kind == CandidateKind::Local {
            existing.kind = CandidateKind::Local;
        }
    } else {
        candidates.push(Candidate {
            kind,
            address,
            // 与参考实现及黄金向量一致，未映射地址固定使用 0.0.0.0:0，避免向 PS5 发送 "::"。
            mapped: SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0),
        });
    }
}
