//! 通知作用域、成员和有界消息队列，规格见 docs/protocol/psn-signaling.md。
use super::*;
impl PsnSession {
    fn mark_console_joined(&mut self) {
        if !self.console_joined {
            log::info!("PSN已核实目标主机加入 stage=console_joined");
            self.console_joined = true;
        }
    }
    fn record_registration(&mut self, data: Zeroizing<[u8; 16]>) -> Result<()> {
        match &self.custom {
            Some(old) if **old != *data => Err(RemoteError::Phase("远程注册数据冲突")),
            Some(_) => Ok(()),
            None => {
                log::info!("PSN已取得注册数据 stage=registration_data");
                self.custom = Some(data);
                Ok(())
            }
        }
    }

    pub(super) fn apply_start_snapshot(&mut self, snapshot: &serde_json::Value) -> Result<()> {
        let Some(target) = self.device else {
            return Ok(());
        };
        let Some(sessions) = snapshot["remotePlaySessions"]
            .as_array()
            .filter(|s| s.len() <= 64)
        else {
            return Ok(());
        };
        let mut matching = sessions
            .iter()
            .filter(|s| s["sessionId"].as_str() == Some(&self.id));
        let Some(session) = matching.next() else {
            return Ok(());
        };
        if matching.next().is_some() {
            return Ok(());
        }
        let member = session["members"]
            .as_array()
            .filter(|m| m.len() <= 64)
            .is_some_and(|members| {
                members.iter().any(|m| {
                    super::super::message::account(&m["accountId"]).ok()
                        == Some(self.client.account_id())
                        && m["deviceUniqueId"]
                            .as_str()
                            .and_then(|id| device_id(id).ok())
                            == Some(target)
                })
            });
        if member {
            self.mark_console_joined();
            if let Some(value) = session["customData1"].as_str().filter(|s| !s.is_empty()) {
                match decode_registration_data(value) {
                    Ok(data) => self.record_registration(data)?,
                    Err(_) => log::warn!("PSN启动快照的注册数据无效 stage=start_snapshot"),
                }
            }
        }
        Ok(())
    }
    fn is_client_member(&self, member: &Member) -> bool {
        if member.device_id == "me" {
            return true;
        }
        if let Some(known) = self.client_device.as_deref() {
            return known == member.device_id;
        }
        // 合法 64 位十六进制 DUID 属于主机，避免将同账号其他主机误判为客户端。
        if device_id(&member.device_id).is_ok() {
            return false;
        }
        let client_platform = matches!(
            member.platform.as_deref(),
            Some("REMOTE_PLAY" | "me" | "Windows")
        );
        if self.phase == SignalPhase::Created && !self.client_joined {
            return client_platform || member.device_id.len() < 64;
        }
        client_platform && member.device_id.len() < 64
    }
    pub(super) async fn receive(
        &mut self,
        stage: &'static str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let notice = self.push.next(stage, deadline, token).await?;
        self.handle_notice(notice, deadline, token).await
    }
    pub(super) async fn handle_notice(
        &mut self,
        notice: Notice,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let old_context = !notice.creation_contexts.contains(&self.push_context)
            && notice
                .creation_contexts
                .iter()
                .any(|context| self.client.creation_record(context).is_some());
        if notice.session_id.as_deref().is_some_and(|id| id != self.id)
            || old_context
            || notice
                .account_id
                .is_some_and(|id| id != self.client.account_id)
        {
            // 迟到的旧会话通知只补录已存在的历史责任。当前媒体会话照常处理自己的通知。
            if !notice.creation_contexts.is_empty() {
                if let Some(id) =
                    Self::creation_notice_id(&self.client, &notice).filter(|id| *id != &self.id)
                {
                    self.client
                        .confirm_historical_notice(&notice.creation_contexts, id)?;
                }
            }
            self.discarded += 1;
            return Ok(());
        }
        match notice.kind {
            NoticeKind::Created { .. } => self.created = true,
            NoticeKind::MembersCreated(members) => {
                for member in members {
                    if member
                        .account_id
                        .is_some_and(|id| id != self.client.account_id)
                    {
                        self.discarded += 1;
                        continue;
                    }
                    // 目标 PS5 也可能带 REMOTE_PLAY 平台，先核对所选主机的完整 DUID。
                    let duid = device_id(&member.device_id).ok();
                    if duid.is_some() && duid == self.device {
                        self.mark_console_joined();
                        continue;
                    }
                    if self.is_client_member(&member) {
                        if member.device_id != "me" {
                            self.client_device = Some(member.device_id);
                        }
                        self.client_joined = true;
                        continue;
                    }
                    let Some(duid) = duid else {
                        self.discarded += 1;
                        continue;
                    };
                    if self.platform == HostPlatform::Ps4
                        && self.phase == SignalPhase::Starting
                        && self.device.is_none()
                    {
                        self.device = Some(duid);
                        self.mark_console_joined();
                    } else {
                        self.discarded += 1;
                    }
                }
            }
            NoticeKind::RegistrationData(data) => {
                self.record_registration(data)?;
            }
            NoticeKind::Message(message) => {
                if message
                    .connection
                    .as_ref()
                    .and_then(|c| c.peer.as_ref())
                    .is_some_and(|p| p.account_id != self.client.account_id)
                {
                    self.discarded += 1;
                    return Ok(());
                }
                if message.action == Action::Terminate {
                    return Err(RemoteError::PsnTransport("主机终止远程会话"));
                }
                if message.action == Action::Result
                    && self.request.is_some_and(|next| message.request_id >= next)
                {
                    self.discarded += 1;
                    return Ok(());
                }
                if message.action == Action::Offer
                    && (self
                        .offers
                        .iter()
                        .any(|old| old.request_id == message.request_id)
                        || matches!(
                            self.phase,
                            SignalPhase::ControlNegotiating
                                | SignalPhase::DataNegotiating
                                | SignalPhase::DataAccepted
                                | SignalPhase::Established
                        ))
                {
                    let fresh = self.remember_offer(&message)?;
                    self.send(&SessionMessage::result(message.request_id), deadline, token)
                        .await?;
                    if !fresh {
                        return Ok(());
                    }
                }
                let bytes = message.payload()?.len();
                if self.messages.len() >= self.config.notices
                    || self.message_bytes + bytes > self.config.notice_bytes
                {
                    return Err(RemoteError::Backpressure);
                }
                self.message_bytes += bytes;
                self.messages.push_back(message);
            }
            NoticeKind::MembersDeleted(members) => {
                for member in members {
                    // 成员退出沿用加入时的账号门控，再核对当前设备身份。
                    if member
                        .account_id
                        .is_some_and(|id| id != self.client.account_id)
                    {
                        self.discarded += 1;
                        continue;
                    }
                    let console_match =
                        self.device.is_some() && device_id(&member.device_id).ok() == self.device;
                    if console_match || self.is_client_member(&member) {
                        return Err(RemoteError::PsnTransport("远程成员退出"));
                    }
                }
            }
            NoticeKind::Deleted => return Err(RemoteError::PsnTransport("PSN会话删除")),
            NoticeKind::Other(_) => self.discarded += 1,
        }
        Ok(())
    }
}
