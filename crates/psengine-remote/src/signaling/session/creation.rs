//! 创建提交守卫和通知候选的归属核实，规格见 docs/protocol/psn-signaling.md。
use super::super::http::{CreateObservation, PendingCreation};
use super::*;
use std::sync::atomic::Ordering;
impl PsnSession {
    pub(super) async fn recover_before_open(
        client: &PsnClient,
        config: &SignalConfig,
        history: &CreationHistory,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Option<Push>> {
        let mut reconciled = client
            .pending_creations()
            .iter()
            .any(|record| !record.candidates.is_empty());
        let Some(mut pending) = client
            .recover_creations_locked(history, deadline, token)
            .await?
        else {
            return Ok(None);
        };
        log::info!("PSN连接阶段：stage=recover_creation");
        let mut push = Push::connect(client, config.clone(), deadline, token).await?;
        let replay_deadline = deadline.min(Instant::now() + config.cleanup_timeout);
        let mut probed: Vec<(String, String)> = Vec::new();
        let result = async {
            loop {
                let can_defer = history.can_defer(&pending);
                let wait_until = if can_defer { replay_deadline } else { deadline };
                let notice = match push.next("等待历史创建通知", wait_until, token).await {
                    Err(RemoteError::Timeout("等待历史创建通知")) if can_defer => {
                        log::info!("PSN历史记录等待后续归属通知：stage=defer_creation");
                        return Ok(!reconciled);
                    }
                    Err(RemoteError::Timeout("等待历史创建通知")) => {
                        return Err(pending.missing_evidence())
                    }
                    result => result?,
                };
                let mut changed = false;
                if !notice.creation_contexts.is_empty() {
                    for mut record in client.pending_creations() {
                        if record.submitted {
                            changed |= Self::record_creation_notice(client, &mut record, &notice)?;
                        }
                    }
                } else if let Some(id) = Self::creation_notice_id(client, &notice) {
                    // 无关联值的通知不能证明归属；仅实时查快照核验，避免把无关会话写入历史候选。
                    let key = (pending.push_context.clone(), id.clone());
                    if probed.len() < 64 && !probed.contains(&key) {
                        probed.push(key);
                        match client
                            .reconcile_candidate(&mut pending, id, deadline, token)
                            .await
                        {
                            Ok(true) => {
                                client.finish_creation(&pending.push_context)?;
                                changed = true;
                            }
                            Ok(false) => {}
                            Err(error @ (RemoteError::Cancelled | RemoteError::CreationStorage(_))) => {
                                return Err(error);
                            }
                            Err(error) => {
                                return Err(RemoteError::CleanupPending {
                                    push_context: pending.push_context.clone(),
                                    cause: Box::new(error),
                                });
                            }
                        }
                    }
                }
                if changed {
                    reconciled = true;
                    match client
                        .recover_creations_locked(history, deadline, token)
                        .await?
                    {
                        Some(next) => pending = next,
                        None => return Ok(false),
                    }
                }
            }
        }
        .await;
        match result {
            Ok(true) => Ok(Some(push)),
            result => {
                // 实际核验或清理过旧会话时，隔离其尚在途的无标识退出通知。
                push.shutdown().await;
                result.map(|_| None)
            }
        }
    }

    pub(super) async fn open_guarded(
        client: Arc<PsnClient>,
        platform: HostPlatform,
        device: Option<[u8; 32]>,
        config: SignalConfig,
        mut push: Push,
        push_context: String,
        slot: tokio::sync::OwnedSemaphorePermit,
        deadline: Instant,
        lifecycle: &CancellationToken,
    ) -> Result<Self> {
        if lifecycle.is_cancelled() {
            push.shutdown().await;
            return Err(RemoteError::Cancelled);
        }
        let mut data1 = Zeroizing::new([0; 16]);
        let mut data2 = Zeroizing::new([0; 16]);
        // 随机输入在远端提交前准备完成，失败时只有本地推送需要回收。
        if getrandom::getrandom(&mut *data1)
            .and_then(|_| getrandom::getrandom(&mut *data2))
            .is_err()
        {
            push.shutdown().await;
            return Err(RemoteError::Config("远程注册随机源"));
        }
        let observation = CreateObservation {
            context: push_context.clone(),
            ..Default::default()
        };
        log::info!("PSN连接阶段：stage=create_session");
        let submitted = client
            .create_tracked(
                &push_context,
                deadline.min(Instant::now() + config.creation_timeout.min(config.stage_timeout)),
                &CancellationToken::default(),
                &observation,
            )
            .await;
        let id = match submitted {
            Ok(id) => id,
            Err(error) => {
                log::error!("PSN创建请求失败：stage=create_session cause={error}");
                let ambiguous = observation.submitted.load(Ordering::Acquire)
                    && !matches!(
                        error,
                        RemoteError::Authorization | RemoteError::Service(400..=499)
                    );
                let error = if ambiguous {
                    Self::cleanup_unknown(
                        &client,
                        &mut push,
                        &push_context,
                        &observation,
                        Instant::now() + config.cleanup_timeout,
                        error,
                    )
                    .await
                } else {
                    match client.finish_creation(&push_context) {
                        Ok(()) => error,
                        Err(storage) => storage,
                    }
                };
                push.shutdown().await;
                return Err(error);
            }
        };
        let mut session = Self {
            client,
            push,
            config,
            id,
            push_context,
            slot: Some(slot),
            runtime: tokio::runtime::Handle::current(),
            cleanup_pending: true,
            platform,
            device,
            client_device: None,
            phase: SignalPhase::Created,
            created: false,
            client_joined: false,
            console_joined: false,
            console_sid: 0,
            data1,
            data2,
            custom: None,
            messages: VecDeque::new(),
            message_bytes: 0,
            offers: VecDeque::new(),
            consumed_offers: VecDeque::new(),
            offer_bytes: 0,
            request: Some(1),
            active: None,
            discarded: 0,
        };
        log::info!("PSN连接阶段：stage=wait_created");
        if let Err(error) = session.wait_for_session_notices(deadline, lifecycle).await {
            log::warn!(
                "PSN创建通知失败：created={} client_joined={} cause={error}",
                session.created,
                session.client_joined
            );
            session.close().await?;
            return Err(error);
        }
        Ok(session)
    }
    async fn cleanup_unknown(
        client: &PsnClient,
        push: &mut Push,
        context: &str,
        observation: &CreateObservation,
        deadline: Instant,
        original: RemoteError,
    ) -> RemoteError {
        let mut pending = client
            .creation_record(context)
            .unwrap_or_else(|| PendingCreation::new(context));
        if let Some(id) = observation
            .id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            let _ = pending.candidate(&id);
        }
        let token = CancellationToken::default();
        let mut queried = Vec::new();
        loop {
            // 已排队的创建通知先消费，健康故障仍保留其归属证据。
            while let Some(notice) = push.try_next() {
                if let Err(error) = Self::record_creation_notice(client, &mut pending, &notice) {
                    return error;
                }
            }
            for id in pending.candidates.clone() {
                // 同一 UUID 的迟到通知可能补齐 context，允许使用新证据再次核验。
                let proof = (id.clone(), pending.confirmed.contains(&id));
                if queried.contains(&proof) {
                    continue;
                }
                queried.push(proof);
                match client
                    .reconcile_candidate(&mut pending, &id, deadline, &token)
                    .await
                {
                    Ok(true) => {
                        return match client.finish_creation(context) {
                            Ok(()) => original,
                            Err(error) => error,
                        };
                    }
                    Ok(false) => {}
                    Err(error @ RemoteError::CreationStorage(_)) => return error,
                    Err(_) => {}
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            match push
                .next(
                    IDLE_NOTICE_WAIT,
                    deadline.min(Instant::now() + Duration::from_millis(40)),
                    &token,
                )
                .await
            {
                Ok(notice) => {
                    if let Err(error) = Self::record_creation_notice(client, &mut pending, &notice)
                    {
                        return error;
                    }
                }
                Err(RemoteError::Timeout(IDLE_NOTICE_WAIT)) => {}
                Err(_) => break,
            }
        }
        if let Err(error) = client.remember_creation(pending) {
            return error;
        }
        RemoteError::CleanupPending {
            push_context: context.into(),
            cause: Box::new(original),
        }
    }
    fn record_creation_notice(
        client: &PsnClient,
        pending: &mut PendingCreation,
        notice: &Notice,
    ) -> Result<bool> {
        let Some(id) = Self::creation_notice_id(client, notice) else {
            return Ok(false);
        };
        let confirmed = notice
            .creation_contexts
            .iter()
            .any(|context| context == &pending.push_context);
        if !notice.creation_contexts.is_empty() && !confirmed {
            client.confirm_historical_notice(&notice.creation_contexts, id)?;
            return Ok(false);
        }
        if pending.candidates.contains(id) && (!confirmed || pending.confirmed.contains(id)) {
            return Ok(false);
        }
        let mut updated = pending.clone();
        updated.candidate(id)?;
        if confirmed {
            updated.confirmed.push(id.clone());
        }
        // 认证推送回显了原请求的随机 context、账号和会话 UUID；删除前先落盘。
        client.remember_creation(updated.clone())?;
        *pending = updated;
        Ok(true)
    }

    pub(super) fn creation_notice_id<'a>(
        client: &PsnClient,
        notice: &'a Notice,
    ) -> Option<&'a String> {
        if notice.account_id != Some(client.account_id()) {
            return None;
        }
        let own_event = match &notice.kind {
            NoticeKind::Created { .. } => true,
            NoticeKind::MembersCreated(members) => members.iter().any(|m| {
                m.account_id == Some(client.account_id())
                    && (m.device_id == "me" || m.platform.as_deref() == Some("REMOTE_PLAY"))
            }),
            _ => false,
        };
        notice.session_id.as_ref().filter(|_| own_event)
    }
}
