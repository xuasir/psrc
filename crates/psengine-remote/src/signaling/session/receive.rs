//! 通知作用域、成员和有界消息队列，规格见 docs/protocol/psn-signaling.md。
use super::*;
impl PsnSession {
    pub(super) async fn receive(
        &mut self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let notice = self.push.next(deadline, token).await?;
        self.handle_notice(notice, deadline, token).await
    }
    pub(super) async fn handle_notice(
        &mut self,
        notice: Notice,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        if notice.session_id.as_deref().is_some_and(|id| id != self.id)
            || notice
                .account_id
                .is_some_and(|id| id != self.client.account_id)
        {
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
                    let own = member.device_id == "me"
                        || self
                            .client_device
                            .as_deref()
                            .is_some_and(|id| member.device_id == id)
                        || member
                            .platform
                            .as_deref()
                            .is_some_and(|p| matches!(p, "REMOTE_PLAY" | "me" | "Windows"));
                    if own || self.phase == SignalPhase::Created {
                        if member.device_id != "me" {
                            self.client_device = Some(member.device_id);
                        }
                        self.client_joined = true;
                        continue;
                    }
                    let Ok(duid) = device_id(&member.device_id) else {
                        self.discarded += 1;
                        continue;
                    };
                    if self.platform == HostPlatform::Ps5 && self.device != Some(duid) {
                        self.discarded += 1;
                        continue;
                    }
                    if self.platform == HostPlatform::Ps4 {
                        if self.device.is_some_and(|d| d != duid) {
                            self.discarded += 1;
                            continue;
                        }
                        self.device = Some(duid);
                    }
                    self.console_joined = true;
                }
            }
            NoticeKind::RegistrationData(data) => {
                if self.custom.as_ref().is_some_and(|old| **old != *data) {
                    return Err(RemoteError::Phase("远程注册数据冲突"));
                }
                self.custom = Some(data);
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
                    let own = member.device_id == "me"
                        || self
                            .client_device
                            .as_deref()
                            .is_some_and(|id| member.device_id == id)
                        || member
                            .platform
                            .as_deref()
                            .is_some_and(|p| matches!(p, "REMOTE_PLAY" | "me" | "Windows"));
                    if self
                        .device
                        .is_some_and(|d| member.device_id == device_hex(&d))
                        || own
                    {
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
