//! 同一PSN会话的控制/数据协商，规格见 docs/protocol/psn-signaling.md。
use super::{
    device_id,
    push::{Push, IDLE_NOTICE_WAIT},
    *,
};
use crate::{RemoteError, Result};
use app_core::{CancellationToken, HostPlatform};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
mod creation;
mod negotiation;
mod receive;
mod udp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePort {
    Control,
    Data,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalPhase {
    Created,
    Starting,
    Started,
    ControlNegotiating,
    ControlAccepted,
    ControlEstablished,
    DataNegotiating,
    DataAccepted,
    Established,
    Closed,
}
#[derive(Clone)]
pub struct RemoteRegistrationData {
    pub data1: Zeroizing<[u8; 16]>,
    pub data2: Zeroizing<[u8; 16]>,
    pub custom: Zeroizing<[u8; 16]>,
}
impl std::fmt::Debug for RemoteRegistrationData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteRegistrationData([REDACTED])")
    }
}
struct Active {
    port: RemotePort,
    local: ConnectionDescription,
    remote: ConnectionDescription,
}
pub struct PsnSession {
    client: Arc<PsnClient>,
    push: Push,
    config: SignalConfig,
    id: String,
    push_context: String,
    cleanup_pending: bool,
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
    runtime: tokio::runtime::Handle,
    platform: HostPlatform,
    device: Option<[u8; 32]>,
    client_device: Option<String>,
    phase: SignalPhase,
    created: bool,
    client_joined: bool,
    console_joined: bool,
    console_sid: u16,
    data1: Zeroizing<[u8; 16]>,
    data2: Zeroizing<[u8; 16]>,
    custom: Option<Zeroizing<[u8; 16]>>,
    messages: VecDeque<SessionMessage>,
    message_bytes: usize,
    offers: VecDeque<SessionMessage>,
    consumed_offers: VecDeque<u16>,
    offer_bytes: usize,
    request: Option<u16>,
    active: Option<Active>,
    pub discarded: u64,
}
impl PsnSession {
    pub async fn open(
        client: Arc<PsnClient>,
        platform: HostPlatform,
        device: Option<[u8; 32]>,
        config: SignalConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        Self::open_with_history(
            client,
            platform,
            device,
            config,
            deadline,
            token,
            &CreationHistory::default(),
        )
        .await
    }

    pub async fn open_with_history(
        client: Arc<PsnClient>,
        platform: HostPlatform,
        device: Option<[u8; 32]>,
        config: SignalConfig,
        deadline: Instant,
        token: &CancellationToken,
        history: &CreationHistory,
    ) -> Result<Self> {
        config.validate()?;
        if platform == HostPlatform::Unknown || platform == HostPlatform::Ps5 && device.is_none() {
            return Err(RemoteError::Config("远程主机平台/设备"));
        }
        let setup_deadline = deadline.min(Instant::now() + config.stage_timeout);
        let permit = client.creation_permit(setup_deadline, token).await?;
        let slot = client.session_slot(setup_deadline, token).await?;
        // 等待名额期间旧会话可能退出，取得名额后再核验旧责任。
        let recovered_push =
            Self::recover_before_open(&client, &config, history, setup_deadline, token).await?;
        if let Some(pending) = client
            .pending_creations()
            .into_iter()
            .find(|r| !history.can_defer(r))
        {
            return Err(RemoteError::CleanupPending {
                push_context: pending.push_context.clone(),
                cause: Box::new(RemoteError::Phase("先确认历史创建清理")),
            });
        }
        let push_context = random_uuid()?;
        let push = match recovered_push {
            Some(push) => push,
            None => Push::connect(&client, config.clone(), setup_deadline, token).await?,
        };
        let (mut sender, receiver) = tokio::sync::oneshot::channel();
        let caller = token.clone();
        tokio::spawn(with_current_log_context(async move {
            // 守卫独占提交与清理；调用者future丢弃仍可等待有限创建结果。
            let _permit = permit;
            let lifecycle = CancellationToken::default();
            let operation = Self::open_guarded(
                client,
                platform,
                device,
                config,
                push,
                push_context,
                slot,
                deadline,
                &lifecycle,
            );
            tokio::pin!(operation);
            let result = tokio::select! {
                result = &mut operation => result,
                _ = sender.closed() => { lifecycle.cancel(); operation.await },
                _ = async { while !caller.is_cancelled() { tokio::time::sleep(Duration::from_millis(10)).await; } } => { lifecycle.cancel(); operation.await },
            };
            let result = match result {
                Ok(mut session) if caller.is_cancelled() => match session.close().await {
                    Ok(()) => Err(RemoteError::Cancelled),
                    Err(error) => Err(error),
                },
                result => result,
            };
            if let Ok(session) = &result {
                session.push.attach_parent(caller.clone());
            }
            if let Err(Ok(mut session)) = sender.send(result) {
                let _ = session.close().await;
            }
        }));
        receiver
            .await
            .map_err(|_| RemoteError::PsnTransport("创建守卫结束"))?
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn phase(&self) -> SignalPhase {
        self.phase
    }
    pub fn device(&self) -> Option<[u8; 32]> {
        self.device
    }
    pub fn registration_data(&self) -> Result<RemoteRegistrationData> {
        Ok(RemoteRegistrationData {
            data1: self.data1.clone(),
            data2: self.data2.clone(),
            custom: self
                .custom
                .clone()
                .ok_or(RemoteError::Phase("等待远程注册数据"))?,
        })
    }
    fn stage_deadline(&self, deadline: Instant) -> Instant {
        deadline.min(Instant::now() + self.config.stage_timeout)
    }
    async fn observe_snapshot(
        &mut self,
        view: bool,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let until = deadline.min(Instant::now() + Duration::from_secs(10));
        match self.client.snapshot(&self.id, view, until, token).await {
            Ok(value)
                if self.phase == SignalPhase::Starting && self.platform == HostPlatform::Ps5 =>
            {
                self.apply_start_snapshot(&value)?
            }
            Ok(_) => {}
            Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
            Err(error) => log::warn!("PSN会话快照查询：{error}"),
        }
        Ok(())
    }
    async fn wait_for_session_notices(
        &mut self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let creating = self.phase == SignalPhase::Created;
        let mut observed = 0;
        let mut checked_start = false;
        let mut until = self.stage_deadline(deadline);
        loop {
            let (first, second) = if creating {
                (self.created, self.client_joined)
            } else {
                (self.console_joined, self.custom.is_some())
            };
            // 每个首次满足的条件对应一次快照和一个新窗口，也覆盖启动前已到达的通知。
            if observed < u8::from(first) + u8::from(second) {
                self.observe_snapshot(creating, self.stage_deadline(deadline), token)
                    .await?;
                observed += 1;
                until = self.stage_deadline(deadline);
                continue;
            }
            let stage = match (creating, first, second) {
                (_, true, true) => return Ok(()),
                (true, _, _) => "等待PSN会话创建和客户端加入",
                (false, false, false) => crate::WAIT_CONSOLE_START,
                (false, true, false) => crate::WAIT_REGISTRATION_DATA,
                (false, false, true) => crate::WAIT_CONSOLE_MEMBER,
            };
            match self.receive(stage, until, token).await {
                Err(RemoteError::Timeout(expired))
                    if expired == stage
                        && !creating
                        && !checked_start
                        && self.platform == HostPlatform::Ps5
                        && Instant::now() < deadline =>
                {
                    checked_start = true;
                    let end = deadline.min(Instant::now() + self.config.cleanup_timeout);
                    log::info!("PSN核实启动会话快照 stage=start_snapshot");
                    self.observe_snapshot(false, end, token).await?;
                    // 查询期间推送仍在接收，优先消费已经到达的通知。
                    for _ in 0..self.config.notices {
                        let Some(notice) = self.push.try_next() else {
                            break;
                        };
                        self.handle_notice(notice, deadline, token).await?;
                    }
                    if self.console_joined && self.custom.is_some() {
                        return Ok(());
                    }
                    if (first, second) == (self.console_joined, self.custom.is_some()) {
                        return Err(RemoteError::Timeout(stage));
                    }
                    observed = u8::from(self.console_joined) + u8::from(self.custom.is_some());
                    until = self.stage_deadline(deadline);
                }
                result => result?,
            }
        }
    }
    pub async fn start(&mut self, deadline: Instant, token: &CancellationToken) -> Result<()> {
        if self.phase != SignalPhase::Created {
            return Err(RemoteError::Phase("启动需要已创建PSN会话"));
        }
        self.phase = SignalPhase::Starting;
        log::info!(
            "PSN连接阶段：stage=start_console platform={:?}",
            self.platform
        );
        let result = async {
            self.client
                .start(
                    &self.id,
                    self.platform.clone(),
                    self.device,
                    &self.data1,
                    &self.data2,
                    self.stage_deadline(deadline),
                    token,
                )
                .await?;
            log::info!("PSN启动请求已接受 stage=start_accepted");
            self.wait_for_session_notices(deadline, token).await?;
            self.phase = SignalPhase::Started;
            Ok(())
        }
        .await;
        if result.is_err() {
            log::warn!(
                "PSN主机启动失败：console_joined={} registration_data={} cause={}",
                self.console_joined,
                self.custom.is_some(),
                result.as_ref().unwrap_err()
            );
            let _ = self.close().await;
        }
        result
    }
    async fn send(
        &self,
        message: &SessionMessage,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        self.client
            .send_message(
                &self.id,
                self.platform.clone(),
                &self.device.ok_or(RemoteError::Phase("等待目标主机成员"))?,
                message,
                deadline,
                token,
            )
            .await
    }
    fn next_request(&mut self) -> Result<u16> {
        let id = self.request.ok_or(RemoteError::Phase("信令请求ID耗尽"))?;
        self.request = id.checked_add(1);
        Ok(id)
    }
    fn remove_message(&mut self, index: usize) -> Result<SessionMessage> {
        let message = self.messages.remove(index).unwrap();
        self.message_bytes -= message.payload()?.len();
        Ok(message)
    }
    pub fn mark_established(&mut self, port: RemotePort) -> Result<()> {
        self.phase = match (port, self.phase) {
            (RemotePort::Control, SignalPhase::ControlAccepted) => SignalPhase::ControlEstablished,
            (RemotePort::Data, SignalPhase::DataAccepted) => SignalPhase::Established,
            _ => return Err(RemoteError::Phase("真实UDP确认后可提交端口就绪")),
        };
        Ok(())
    }
    pub async fn poll(&mut self, deadline: Instant, token: &CancellationToken) -> Result<()> {
        let result = self
            .poll_during(
                deadline,
                deadline.saturating_duration_since(Instant::now()),
                token,
            )
            .await;
        if result.is_err() {
            let _ = self.close().await;
        }
        result
    }
    /// 闲置接收使用短期限，已消费通知的 HTTP 回复保留完整阶段预算。
    /// 组合任务在错误返回后统一停止相关操作并 await close。
    pub async fn poll_during(
        &mut self,
        deadline: Instant,
        idle_wait: Duration,
        token: &CancellationToken,
    ) -> Result<()> {
        let notice = match self
            .push
            .next(
                IDLE_NOTICE_WAIT,
                deadline.min(Instant::now() + idle_wait),
                token,
            )
            .await
        {
            Err(RemoteError::Timeout(IDLE_NOTICE_WAIT)) => return Ok(()),
            result => result,
        };
        match notice {
            Ok(notice) => self.handle_notice(notice, deadline, token).await,
            Err(error) => Err(error),
        }
    }
    pub async fn close(&mut self) -> Result<()> {
        if self.phase == SignalPhase::Closed && !self.cleanup_pending {
            return Ok(());
        }
        self.phase = SignalPhase::Closed;
        self.push.shutdown().await;
        self.messages.clear();
        self.offers.clear();
        self.consumed_offers.clear();
        self.offer_bytes = 0;
        self.message_bytes = 0;
        self.active = None;
        self.custom = None;
        self.client_device = None;
        zeroize::Zeroize::zeroize(&mut *self.data1);
        zeroize::Zeroize::zeroize(&mut *self.data2);
        let result = self
            .client
            .close_owned(
                &self.id,
                &self.push_context,
                Instant::now() + self.config.cleanup_timeout,
            )
            .await;
        // 失败责任交给客户端有界待清理记录，结束确认覆盖本轮任务。
        self.cleanup_pending = false;
        self.slot = None;
        result
    }
}
impl Drop for PsnSession {
    fn drop(&mut self) {
        if self.cleanup_pending {
            // 正式生命周期显式await close；提前丢弃时补做一次有限成员清理。
            {
                let runtime = self.runtime.clone();
                let client = self.client.clone();
                let id = self.id.clone();
                let context = self.push_context.clone();
                let timeout = self.config.cleanup_timeout;
                let slot = self.slot.take();
                let mut pending = PendingCreation::new(&context);
                let _ = pending.candidate(&id);
                pending.confirmed.push(id.clone());
                if let Err(error) = client.remember_creation(pending) {
                    log::warn!("PSN Drop责任落盘：{error}");
                }
                runtime.spawn(with_current_log_context(async move {
                    let _slot = slot;
                    let _ = client
                        .close_owned(&id, &context, Instant::now() + timeout)
                        .await;
                }));
            }
        }
    }
}
