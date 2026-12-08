//! 有界双向探测与原socket交接，规格见 docs/protocol/holepunch.md。
use super::targets::Target;
use super::*;
use crate::{
    signaling::{Candidate, CandidateKind, ConnectionDescription},
    RemoteError, Result,
};
use app_core::CancellationToken;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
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
    announced_local: SocketAddr,
    consumed: Arc<AtomicBool>,
}
impl ProbeProof {
    pub(crate) fn consume(&self) -> bool {
        // 克隆共享消费标记；原公告端口回收后重用也保持跨轮证明隔离。
        !self.consumed.swap(true, Ordering::AcqRel)
    }
    pub fn candidate(&self) -> &Candidate {
        &self.candidate
    }
    pub fn local_address(&self) -> SocketAddr {
        self.local_address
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
                candidate.kind == CandidateKind::Local && candidate.address == self.announced_local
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
    pub(crate) async fn confirm_after_accept(
        &mut self,
        config: &HolePunchConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        // 主机在 ACCEPT/RESULT 后继续探测；原 socket 完成确认后交给注册或媒体。
        let end = deadline.min(Instant::now() + config.reverse_timeout);
        let source = self.socket.peer_addr()?;
        let mut bytes = [0; 2049];
        loop {
            check(deadline, token)?;
            let size = match bounded(
                async { Ok(self.socket.recv(&mut bytes).await?) },
                end,
                token,
            )
            .await
            {
                Ok(size) => size,
                Err(RemoteError::Timeout(_)) => {
                    check(deadline, token)?;
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            self.stats.received += 1;
            if self.stats.received > config.max_packets {
                return Err(RemoteError::ReceiveWindow);
            }
            let packet = match ProbePacket::parse(&bytes[..size]) {
                Ok(packet) if packet.matches(&self.proof.local, &self.proof.remote) => packet,
                _ => {
                    self.stats.discarded += 1;
                    continue;
                }
            };
            if packet.kind == ProbeKind::Request {
                let response = packet.response(source)?.encode();
                bounded(
                    async {
                        self.socket.send(&response).await?;
                        Ok(())
                    },
                    deadline,
                    token,
                )
                .await?;
                self.stats.sent += 1;
            }
        }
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
        let mut targets = self.targets(remote, &peer, config)?;
        if targets.is_empty() {
            return Err(RemoteError::Invalid("可用主机候选"));
        }
        let mut by_source: HashMap<_, _> = targets
            .iter()
            .enumerate()
            .map(|(index, target)| ((target.lane, target.candidate.address), index))
            .collect();
        let mut by_request: HashMap<_, _> = targets
            .iter()
            .enumerate()
            .map(|(index, target)| ((target.lane, target.request), index))
            .collect();
        let mut stats = PunchStats::default();
        let mut bytes = [0; 2049];
        loop {
            check(deadline, token)?;
            let now = Instant::now();
            for (index, target) in targets.iter_mut().enumerate() {
                if index % 256 == 0 {
                    tokio::task::yield_now().await;
                }
                check(deadline, token)?;
                if target
                    .response
                    .is_some_and(|time| now >= time + config.reverse_timeout)
                    && !target.reverse
                    && !target.expired
                {
                    target.expired = true;
                    stats.one_way += 1;
                }
                if !target.expired && target.sent < target.attempts && now >= target.next {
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
                    target.next = Instant::now() + target.wait;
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
                    let existing = by_source.get(&(lane, source)).copied();
                    let matched =
                        by_request
                            .get(&(lane, packet.request))
                            .copied()
                            .filter(|&index| {
                                targets[index].request == packet.request && targets[index].sent > 0
                            });
                    if packet.kind == ProbeKind::Response && matched.is_none() {
                        stats.discarded += 1;
                        continue;
                    }
                    let index = if let Some(index) = existing {
                        if packet.kind == ProbeKind::Response && matched != Some(index) {
                            if targets[index].response.is_some() {
                                stats.discarded += 1;
                                continue;
                            }
                            // 回包来源可落在另一个公告地址；用本 socket 实发 ID 关联。
                            let matched = matched.unwrap();
                            if by_request.get(&(lane, targets[index].request)) == Some(&index) {
                                by_request.remove(&(lane, targets[index].request));
                            }
                            targets[index].request = targets[matched].request;
                            targets[index].packet = targets[matched].packet;
                            targets[index].sent = targets[matched].sent;
                        }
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
                        let mut target =
                            Target::new(lane, candidate, &self.identity, &peer, config, false)?;
                        // 非公告响应由本socket实际发送ID证明，保留关联请求用于双向确认。
                        if let Some(matched) = matched {
                            target.request = targets[matched].request;
                            target.packet = targets[matched].packet;
                            target.sent = targets[matched].sent;
                        }
                        targets.push(target);
                        stats.derived += 1;
                        let index = targets.len() - 1;
                        by_source.insert((lane, source), index);
                        by_request
                            .entry((lane, targets[index].request))
                            .or_insert(index);
                        index
                    };
                    let target = &mut targets[index];
                    if target.expired {
                        stats.discarded += 1;
                        continue;
                    }
                    // 身份和实发请求关联成功后，把原探测 socket 转为完整通信角色。
                    if let Some(ttl) = self.lanes[lane].probe_ttl {
                        self.lanes[lane].socket.set_ttl(ttl)?;
                        self.lanes[lane].probe_ttl = None;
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
                        let announced_local = selected_lane.announced_local;
                        // 成功交接前等待全部未选中映射，失败统一释放当前所有权。
                        release_lanes(&mut self.lanes, Some(lane)).await?;
                        check(deadline, token)?;
                        let proof = ProbeProof {
                            local: self.identity.clone(),
                            remote: peer,
                            candidate,
                            local_address,
                            announced_local,
                            consumed: Arc::new(AtomicBool::new(false)),
                        };
                        return Ok((lane, proof, stats));
                    }
                }
            }
            if targets.iter().all(|t| {
                t.expired
                    || (t.sent >= t.attempts && t.response.is_none() && Instant::now() >= t.next)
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
