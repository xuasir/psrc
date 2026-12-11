//! OFFER/RESULT/ACCEPT及重复治理，规格见 docs/protocol/psn-signaling.md。
use super::*;
impl PsnSession {
    async fn message(
        &mut self,
        action: Action,
        request: Option<u16>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<SessionMessage> {
        let stage = match action {
            Action::Offer => "等待主机 OFFER",
            Action::Result => "等待主机 RESULT",
            Action::Accept => "等待主机 ACCEPT",
            _ => "等待PSN会话消息",
        };
        loop {
            if token.is_cancelled() {
                return Err(RemoteError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(RemoteError::Timeout(stage));
            }
            if let Some(index) = self
                .messages
                .iter()
                .position(|m| m.action == action && request.is_none_or(|id| m.request_id == id))
            {
                let message = self.remove_message(index)?;
                if message.error != 0 {
                    log::warn!(
                        "PSN主机拒绝信令消息：stage=signal_rejected action={:?} error={}",
                        message.action,
                        message.error
                    );
                    return Err(RemoteError::SignalRejected(message.error));
                }
                return Ok(message);
            }
            // 等待RESULT/ACCEPT时，主机可重复OFFER；及时回复对应RESULT。
            if action != Action::Offer {
                if let Some(index) = self.messages.iter().position(|m| {
                    m.action == Action::Offer
                        && !self.offers.iter().any(|old| old.request_id == m.request_id)
                }) {
                    let offer = self.remove_message(index)?;
                    let fresh = self.remember_offer(&offer)?;
                    self.send(&SessionMessage::result(offer.request_id), deadline, token)
                        .await?;
                    if fresh {
                        self.message_bytes += offer.payload()?.len();
                        self.messages.push_back(offer);
                    }
                    continue;
                }
            }
            self.receive(stage, deadline, token).await?;
        }
    }
    pub(super) fn remember_offer(&mut self, offer: &SessionMessage) -> Result<bool> {
        if offer.error != 0 {
            return Err(RemoteError::SignalRejected(offer.error));
        }
        if let Some(old) = self
            .offers
            .iter()
            .find(|m| m.request_id == offer.request_id)
        {
            if old != offer {
                return Err(RemoteError::Phase("同请求ID的OFFER冲突"));
            }
            return Ok(false);
        }
        self.offer_bytes += offer.payload()?.len();
        self.offers.push_back(offer.clone());
        while self.offers.len() > 16 || self.offer_bytes > self.config.notice_bytes {
            self.offer_bytes -= self.offers.pop_front().unwrap().payload()?.len();
        }
        Ok(true)
    }
    pub async fn offer(
        &mut self,
        port: RemotePort,
        mut local: ConnectionDescription,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ConnectionDescription> {
        if !matches!(
            (port, self.phase),
            (RemotePort::Control, SignalPhase::Started)
                | (RemotePort::Data, SignalPhase::ControlEstablished)
        ) {
            return Err(RemoteError::Phase("控制/数据端口按顺序协商"));
        }
        local.validate()?;
        log::info!("PSN连接阶段：port={port:?} stage=wait_offer");
        let result = async {
            // 预备 OFFER 占用一个请求号，报文保留准备时已知的主机 SID。
            self.next_request()?;
            local.peer_sid = self.console_sid;
            let offer_deadline = self.stage_deadline(deadline);
            let remote = loop {
                let offer = self
                    .message(Action::Offer, None, offer_deadline, token)
                    .await?;
                self.remember_offer(&offer)?;
                let consumed = self.consumed_offers.contains(&offer.request_id);
                let reply_deadline = if consumed {
                    offer_deadline
                } else {
                    self.stage_deadline(deadline)
                };
                self.send(
                    &SessionMessage::result(offer.request_id),
                    reply_deadline,
                    token,
                )
                .await?;
                if !consumed {
                    self.consumed_offers.push_back(offer.request_id);
                    if self.consumed_offers.len() > 16 {
                        self.consumed_offers.pop_front();
                    }
                    break offer
                        .connection
                        .ok_or(RemoteError::Invalid("主机OFFER缺少候选"))?;
                }
            };
            self.console_sid = remote.sid;
            local.peer = Some(PeerIdentity {
                account_id: self.client.account_id,
                platform: "REMOTE_PLAY".into(),
            });
            let request = self.next_request()?;
            log::info!(
                "PSN连接阶段：port={port:?} stage=offer_result candidates={}",
                remote.candidates.len()
            );
            self.phase = match port {
                RemotePort::Control => SignalPhase::ControlNegotiating,
                RemotePort::Data => SignalPhase::DataNegotiating,
            };
            self.send(
                &SessionMessage {
                    action: Action::Offer,
                    request_id: request,
                    error: 0,
                    connection: Some(local.clone()),
                },
                self.stage_deadline(deadline),
                token,
            )
            .await?;
            self.message(
                Action::Result,
                Some(request),
                self.stage_deadline(deadline),
                token,
            )
            .await?;
            log::info!("PSN连接阶段：port={port:?} stage=offer_acked");
            self.observe_snapshot(true, self.stage_deadline(deadline), token)
                .await?;
            self.active = Some(Active {
                port,
                local,
                remote: remote.clone(),
            });
            Ok(remote)
        }
        .await;
        if let Err(error) = &result {
            log::warn!("PSN协商阶段失败：port={port:?} stage=offer_failed cause={error}");
            let _ = self.close().await;
        }
        result
    }
    pub async fn accept(
        &mut self,
        port: RemotePort,
        selected: Candidate,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ConnectionDescription> {
        self.accept_inner(port, selected, None, deadline, token)
            .await
    }
    pub async fn accept_verified(
        &mut self,
        port: RemotePort,
        proof: &crate::holepunch::ProbeProof,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ConnectionDescription> {
        self.accept_inner(
            port,
            proof.candidate().clone(),
            Some(proof),
            deadline,
            token,
        )
        .await
    }
    async fn accept_inner(
        &mut self,
        port: RemotePort,
        selected: Candidate,
        proof: Option<&crate::holepunch::ProbeProof>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ConnectionDescription> {
        let active = self
            .active
            .as_ref()
            .ok_or(RemoteError::Phase("OFFER完成后可选择候选"))?;
        if active.port != port
            || !matches!(
                self.phase,
                SignalPhase::ControlNegotiating | SignalPhase::DataNegotiating
            )
        {
            return Err(RemoteError::Phase("接受当前协商端口"));
        }
        let local_sid = active.local.sid;
        let remote_sid = active.remote.sid;
        if let Some(proof) = proof {
            if !proof.validates(&active.local, &active.remote) || !proof.consume() {
                return Err(RemoteError::Identity);
            }
        } else if !active.remote.candidates.contains(&selected) {
            return Err(RemoteError::Invalid("选择已通知的主机候选"));
        }
        let connection = ConnectionDescription {
            sid: local_sid,
            peer_sid: remote_sid,
            key: Zeroizing::new([0; 16]),
            nat_type: 0,
            candidates: vec![selected],
            route_mac: None,
            peer: Some(PeerIdentity {
                account_id: self.client.account_id,
                platform: "REMOTE_PLAY".into(),
            }),
            hashed_id: Zeroizing::new([0; 20]),
        };
        log::info!("PSN连接阶段：port={port:?} stage=accept");
        let result = async {
            let request = self.next_request()?;
            self.send(
                &SessionMessage {
                    action: Action::Accept,
                    request_id: request,
                    error: 0,
                    connection: Some(connection),
                },
                self.stage_deadline(deadline),
                token,
            )
            .await?;
            let accept = self
                .message(Action::Accept, None, self.stage_deadline(deadline), token)
                .await?;
            let remote = accept
                .connection
                .ok_or(RemoteError::Invalid("主机ACCEPT缺少描述"))?;
            if remote.sid != remote_sid || remote.peer_sid != local_sid {
                return Err(RemoteError::Phase("ACCEPT会话身份冲突"));
            }
            self.send(
                &SessionMessage::result(accept.request_id),
                self.stage_deadline(deadline),
                token,
            )
            .await?;
            self.phase = match port {
                RemotePort::Control => SignalPhase::ControlAccepted,
                RemotePort::Data => SignalPhase::DataAccepted,
            };
            self.active = None;
            Ok(remote)
        }
        .await;
        if let Err(error) = &result {
            log::warn!("PSN协商阶段失败：port={port:?} stage=accept_failed cause={error}");
            let _ = self.close().await;
        }
        result
    }
}
