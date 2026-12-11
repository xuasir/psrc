//! 公告候选、低 TTL 探测与实际目标组合，保持有限资源预算。
use super::*;
use crate::signaling::{Candidate, CandidateKind, ConnectionDescription};
use std::{collections::HashSet, net::SocketAddr};

pub(super) struct Target {
    pub lane: usize,
    pub candidate: Candidate,
    pub request: [u8; 5],
    pub packet: [u8; 88],
    pub sent: u8,
    pub attempts: u8,
    pub wait: Duration,
    pub next: Instant,
    pub response: Option<Instant>,
    pub reverse: bool,
    pub observed: Option<SocketAddr>,
    pub expired: bool,
}
impl Target {
    pub fn new(
        lane: usize,
        candidate: Candidate,
        local: &ProbeIdentity,
        remote: &ProbeIdentity,
        config: &HolePunchConfig,
        probe_only: bool,
    ) -> Result<Self> {
        let mut request = [0; 5];
        getrandom::getrandom(&mut request).map_err(|_| RemoteError::Config("候选请求随机源"))?;
        Ok(Self {
            lane,
            candidate,
            request,
            packet: ProbePacket::request(local, remote, request).encode(),
            sent: 0,
            attempts: if probe_only { 1 } else { config.attempts },
            // 低 TTL 只发送一次，接收保留到普通候选重试窗口结束。
            wait: config.retry_interval
                * if probe_only {
                    config.attempts as u32
                } else {
                    1
                },
            next: Instant::now(),
            response: None,
            reverse: false,
            observed: None,
            expired: false,
        })
    }
}
impl PreparedCandidates {
    pub(super) fn targets(
        &self,
        remote: &ConnectionDescription,
        peer: &ProbeIdentity,
        config: &HolePunchConfig,
    ) -> Result<Vec<Target>> {
        let mut targets = Vec::new();
        let mut unique = HashSet::new();
        let limit = config.max_targets - config.derived.min(config.max_targets.saturating_sub(1));
        let mut append = |lane: usize, candidate: &Candidate| -> Result<()> {
            if targets.len() < limit && unique.insert((lane, candidate.address)) {
                targets.push(Target::new(
                    lane,
                    candidate.clone(),
                    &self.identity,
                    peer,
                    config,
                    self.lanes[lane].probe_ttl.is_some(),
                )?);
            }
            Ok(())
        };
        // 真实公告先覆盖每个地址族，随后扩展常规接口组合。
        for round in 0..self.lanes.len().min(16) {
            for candidate in &remote.candidates {
                if !usable(candidate.address) || matches!(candidate.kind, CandidateKind::Other(_)) {
                    continue;
                }
                if let Some((lane, _)) = self
                    .lanes
                    .iter()
                    .enumerate()
                    .filter(|(_, lane)| {
                        lane.probe_ttl.is_none()
                            && lane.local.is_ipv4() == candidate.address.is_ipv4()
                    })
                    .nth(round)
                {
                    append(lane, candidate)?;
                }
            }
        }
        if self.stats.port_guessing {
            // 公告与推导来源继续共用原路径；额外 socket 只探测主机公网角色。
            for candidate in &remote.candidates {
                if !usable(candidate.address)
                    || !matches!(candidate.kind, CandidateKind::Stun | CandidateKind::Static)
                {
                    continue;
                }
                for (lane, socket) in self.lanes.iter().enumerate() {
                    if socket.probe_ttl.is_some() && candidate.address.is_ipv4() {
                        append(lane, candidate)?;
                    }
                }
            }
            if let Some(base) = remote.candidates.iter().find(|c| {
                !local_ip(c.address.ip())
                    && matches!(c.kind, CandidateKind::Stun | CandidateKind::Static)
            }) {
                for _ in 0..config.random_targets {
                    let mut bytes = [0; 2];
                    getrandom::getrandom(&mut bytes)
                        .map_err(|_| RemoteError::Config("NAT随机源"))?;
                    let mut candidate = base.clone();
                    candidate.kind = CandidateKind::Derived;
                    candidate
                        .address
                        .set_port(1024 + (u16::from_be_bytes(bytes) as u32 % 64512) as u16);
                    // 随机端口目标只在普通主接口上发送，低 TTL 额外探测 socket 仅面向主机公告公网候选。
                    for (lane, socket) in self.lanes.iter().enumerate() {
                        if socket.probe_ttl.is_none()
                            && socket.local.is_ipv4() == candidate.address.is_ipv4()
                        {
                            append(lane, &candidate)?;
                        }
                    }
                }
            }
        }
        Ok(targets)
    }
}
