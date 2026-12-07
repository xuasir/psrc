//! 有界双向探测与原socket交接，规格见 docs/protocol/holepunch.md。
use super::*;
use crate::{
    signaling::{Candidate, CandidateKind, ConnectionDescription},
    RemoteError, Result,
};
use app_core::CancellationToken;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
#[derive(Debug, Default, Clone)]
pub struct PunchStats {
    pub sent: usize,
    pub received: usize,
    pub discarded: usize,
    pub derived: usize,
    pub one_way: usize,
    pub failed_sends: usize,
}
#[derive(Debug, Clone)]
pub struct ProbeProof {
    local: ProbeIdentity,
    remote: ProbeIdentity,
    candidate: Candidate,
    local_address: SocketAddr,
}
impl ProbeProof {
    pub fn candidate(&self) -> &Candidate {
        &self.candidate
    }
    pub(crate) fn validates(
        &self,
        local: &ConnectionDescription,
        remote: &ConnectionDescription,
    ) -> bool {
        self.local.sid == local.sid
            && self.local.hashed_id == local.hashed_id
            && self.remote.sid == remote.sid
            && self.remote.hashed_id == remote.hashed_id
            && local.candidates.iter().any(|candidate| {
                candidate.kind == CandidateKind::Local && candidate.address == self.local_address
            })
    }
}
pub struct PunchedSocket {
    socket: UdpSocket,
    proof: ProbeProof,
    mapping: Option<MappingLease>,
    pub stats: PunchStats,
    pub preparation: PreparationStats,
}
impl PunchedSocket {
    pub fn proof(&self) -> &ProbeProof {
        &self.proof
    }
    pub fn socket(&self) -> &UdpSocket {
        &self.socket
    }
    pub async fn into_std(mut self) -> Result<(std::net::UdpSocket, Option<MappingLease>)> {
        let socket = match self.socket.into_std() {
            Ok(socket) => socket,
            Err(error) => {
                // 原端口转入blocking worker失败时，同样等待映射回收。
                if let Some(lease) = &mut self.mapping {
                    lease.release().await?;
                }
                return Err(error.into());
            }
        };
        Ok((socket, self.mapping))
    }
    pub async fn close(mut self) -> Result<()> {
        if let Some(lease) = &mut self.mapping {
            lease.release().await?;
        }
        Ok(())
    }
}
struct Target {
    lane: usize,
    candidate: Candidate,
    request: [u8; 5],
    packet: [u8; 88],
    sent: u8,
    next: Instant,
    response: Option<Instant>,
    reverse: bool,
    observed: Option<SocketAddr>,
    expired: bool,
}
impl Target {
    fn new(
        lane: usize,
        candidate: Candidate,
        local: &ProbeIdentity,
        remote: &ProbeIdentity,
    ) -> Result<Self> {
        let mut request = [0; 5];
        getrandom::getrandom(&mut request).map_err(|_| RemoteError::Config("候选请求随机源"))?;
        let packet = ProbePacket::request(local, remote, request).encode();
        Ok(Self {
            lane,
            candidate,
            request,
            packet,
            sent: 0,
            next: Instant::now(),
            response: None,
            reverse: false,
            observed: None,
            expired: false,
        })
    }
}
impl PreparedCandidates {
    pub async fn punch(
        mut self,
        remote: &ConnectionDescription,
        config: &HolePunchConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<PunchedSocket> {
        match self.punch_inner(remote, config, deadline, token).await {
            Ok((lane, proof, stats)) => {
                let selected = self.lanes.swap_remove(lane);
                Ok(PunchedSocket {
                    socket: selected.socket,
                    mapping: selected.mapping,
                    proof,
                    stats,
                    preparation: self.stats,
                })
            }
            Err(error) => {
                self.close().await?;
                Err(error)
            }
        }
    }
    async fn punch_inner(
        &mut self,
        remote: &ConnectionDescription,
        config: &HolePunchConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<(usize, ProbeProof, PunchStats)> {
        config.validate()?;
        remote.validate()?;
        check(deadline, token)?;
        let peer = ProbeIdentity {
            sid: remote.sid,
            hashed_id: remote.hashed_id.clone(),
        };
        let mut targets = Vec::new();
        // 每个公告地址先获得一个同族socket，再用剩余预算扩展组合。
        for round in 0..self.lanes.len() {
            for candidate in &remote.candidates {
                if !usable(candidate.address) || matches!(candidate.kind, CandidateKind::Other(_)) {
                    continue;
                }
                let compatible = self
                    .lanes
                    .iter()
                    .enumerate()
                    .filter(|(_, lane)| lane.local.is_ipv4() == candidate.address.is_ipv4())
                    .nth(round);
                if let Some((lane, _)) = compatible {
                    if targets.len() >= config.max_targets {
                        break;
                    }
                    if !targets.iter().any(|t: &Target| {
                        t.lane == lane && t.candidate.address == candidate.address
                    }) {
                        targets.push(Target::new(lane, candidate.clone(), &self.identity, &peer)?);
                    }
                }
            }
        }
        // 随机NAT采用有限公网端口猜测，实际公告候选始终优先。
        if self.stats.allocation.contains(&PortAllocation::Random) {
            if let Some(base) = remote.candidates.iter().find(|c| {
                !local_ip(c.address.ip())
                    && matches!(c.kind, CandidateKind::Stun | CandidateKind::Static)
            }) {
                for _ in 0..config.random_targets {
                    if targets.len() >= config.max_targets {
                        break;
                    }
                    let mut bytes = [0; 2];
                    getrandom::getrandom(&mut bytes)
                        .map_err(|_| RemoteError::Config("NAT随机源"))?;
                    let port = 1024 + (u16::from_be_bytes(bytes) as u32 % 64512) as u16;
                    let mut candidate = base.clone();
                    candidate.kind = CandidateKind::Derived;
                    candidate.address.set_port(port);
                    for (lane, socket) in self.lanes.iter().enumerate() {
                        if targets.len() >= config.max_targets {
                            break;
                        }
                        if socket.local.is_ipv4() == candidate.address.is_ipv4()
                            && !targets
                                .iter()
                                .any(|t| t.lane == lane && t.candidate.address == candidate.address)
                        {
                            targets.push(Target::new(
                                lane,
                                candidate.clone(),
                                &self.identity,
                                &peer,
                            )?);
                        }
                    }
                }
            }
        }
        if targets.is_empty() {
            return Err(RemoteError::Invalid("可用主机候选"));
        }
        let mut stats = PunchStats::default();
        let mut bytes = [0; 2049];
        loop {
            check(deadline, token)?;
            let now = Instant::now();
            for target in &mut targets {
                if target
                    .response
                    .is_some_and(|time| now >= time + config.reverse_timeout)
                    && !target.reverse
                    && !target.expired
                {
                    target.expired = true;
                    stats.one_way += 1;
                }
                if !target.expired && target.sent < config.attempts && now >= target.next {
                    let sent = bounded(
                        async {
                            self.lanes[target.lane]
                                .socket
                                .send_to(&target.packet, target.candidate.address)
                                .await?;
                            Ok(())
                        },
                        deadline,
                        token,
                    )
                    .await;
                    match sent {
                        Ok(()) => {}
                        Err(RemoteError::Io(_)) => {
                            target.expired = true;
                            stats.failed_sends += 1;
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                    target.sent += 1;
                    target.next = now + config.retry_interval;
                    stats.sent += 1;
                }
            }
            for lane in 0..self.lanes.len() {
                // 单socket每轮最多16包，保持IPv4/IPv6与取消检查公平。
                for _ in 0..16 {
                    check(deadline, token)?;
                    let (size, source) = match self.lanes[lane].socket.try_recv_from(&mut bytes) {
                        Ok(value) => value,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(e) => return Err(e.into()),
                    };
                    stats.received += 1;
                    if stats.received > config.max_packets {
                        return Err(RemoteError::ReceiveWindow);
                    }
                    let packet = match ProbePacket::parse(&bytes[..size]) {
                        Ok(packet) if packet.matches(&self.identity, &peer) && usable(source) => {
                            packet
                        }
                        _ => {
                            stats.discarded += 1;
                            continue;
                        }
                    };
                    let existing = targets
                        .iter()
                        .position(|t| t.lane == lane && t.candidate.address == source);
                    let matched = targets
                        .iter()
                        .position(|t| t.lane == lane && t.request == packet.request && t.sent > 0);
                    if packet.kind == ProbeKind::Response && matched.is_none() {
                        stats.discarded += 1;
                        continue;
                    }
                    let index = if let Some(index) = existing {
                        index
                    } else {
                        if stats.derived >= config.derived || targets.len() >= config.max_targets {
                            stats.discarded += 1;
                            continue;
                        }
                        let candidate = Candidate {
                            kind: CandidateKind::Derived,
                            address: source,
                            mapped: SocketAddr::new(source.ip(), 0),
                        };
                        let mut target = Target::new(lane, candidate, &self.identity, &peer)?;
                        // 非公告响应由本socket实际发送ID证明，保留关联请求用于双向确认。
                        if let Some(matched) = matched {
                            target.request = targets[matched].request;
                            target.packet = targets[matched].packet;
                            target.sent = targets[matched].sent;
                        }
                        targets.push(target);
                        stats.derived += 1;
                        targets.len() - 1
                    };
                    let target = &mut targets[index];
                    if target.expired {
                        stats.discarded += 1;
                        continue;
                    }
                    match packet.kind {
                        ProbeKind::Request => {
                            let response = packet.response(source)?.encode();
                            let sent = bounded(
                                async {
                                    self.lanes[lane].socket.send_to(&response, source).await?;
                                    Ok(())
                                },
                                deadline,
                                token,
                            )
                            .await;
                            match sent {
                                Ok(()) => {}
                                Err(RemoteError::Io(_)) => {
                                    target.expired = true;
                                    stats.failed_sends += 1;
                                    continue;
                                }
                                Err(error) => return Err(error),
                            }
                            stats.sent += 1;
                            target.reverse = true;
                            if target.sent == 0 {
                                target.next = Instant::now();
                            }
                        }
                        ProbeKind::Response => {
                            if packet.request != target.request || target.sent == 0 {
                                stats.discarded += 1;
                                continue;
                            }
                            target.response.get_or_insert(Instant::now());
                            if source.is_ipv4() {
                                target.observed = packet.observed_ipv4();
                            }
                        }
                    }
                    if target.response.is_some() && target.reverse {
                        let mut candidate = target.candidate.clone();
                        let selected_lane = &self.lanes[lane];
                        candidate.mapped =
                            if candidate.kind == CandidateKind::Local || local_ip(source.ip()) {
                                selected_lane.local
                            } else {
                                target
                                    .observed
                                    .or(selected_lane.public)
                                    .unwrap_or(selected_lane.local)
                            };
                        bounded(
                            async {
                                selected_lane.socket.connect(source).await?;
                                Ok(())
                            },
                            deadline,
                            token,
                        )
                        .await?;
                        let local_address = selected_lane.local;
                        // 成功交接前等待全部未选中映射，失败统一释放当前所有权。
                        release_lanes(&mut self.lanes, Some(lane)).await?;
                        check(deadline, token)?;
                        let proof = ProbeProof {
                            local: self.identity.clone(),
                            remote: peer,
                            candidate,
                            local_address,
                        };
                        return Ok((lane, proof, stats));
                    }
                }
            }
            if targets.iter().all(|t| {
                t.expired
                    || (t.sent >= config.attempts
                        && t.response.is_none()
                        && Instant::now() >= t.next)
            }) {
                return Err(RemoteError::Timeout("双向候选探测"));
            }
            bounded(
                async {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    Ok(())
                },
                deadline,
                token,
            )
            .await?;
        }
    }
}
