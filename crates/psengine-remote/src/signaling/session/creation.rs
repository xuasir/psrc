//! 创建提交守卫和通知候选的归属核实，规格见 docs/protocol/psn-signaling.md。
use super::super::http::{CreateObservation, PendingCreation};
use super::*;
use std::sync::atomic::Ordering;
impl PsnSession {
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
        let submitted = client
            .create_tracked(
                &push_context,
                deadline.min(Instant::now() + config.creation_timeout),
                &CancellationToken::default(),
                &observation,
            )
            .await;
        let id = match submitted {
            Ok(id) => id,
            Err(error) => {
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
        if let Err(error) = session.wait_created(deadline, lifecycle).await {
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
                Self::creation_candidate(client, &mut pending, notice);
            }
            for id in pending.candidates.clone() {
                if queried.contains(&id) {
                    continue;
                }
                queried.push(id.clone());
                if matches!(
                    client
                        .reconcile_candidate(&mut pending, &id, deadline, &token)
                        .await,
                    Ok(true)
                ) {
                    return match client.finish_creation(context) {
                        Ok(()) => original,
                        Err(error) => error,
                    };
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            match push
                .next(
                    deadline.min(Instant::now() + Duration::from_millis(40)),
                    &token,
                )
                .await
            {
                Ok(notice) => Self::creation_candidate(client, &mut pending, notice),
                Err(RemoteError::Timeout("PSN阶段")) => {}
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
    fn creation_candidate(client: &PsnClient, pending: &mut PendingCreation, notice: Notice) {
        if notice.account_id != Some(client.account_id()) {
            return;
        }
        let useful = match notice.kind {
            NoticeKind::Created { .. } => true,
            NoticeKind::MembersCreated(members) => members.iter().any(|m| {
                m.account_id == Some(client.account_id())
                    && (m.device_id == "me" || m.platform.as_deref() == Some("REMOTE_PLAY"))
            }),
            _ => false,
        };
        if useful {
            if let Some(id) = notice.session_id {
                let _ = pending.candidate(&id);
            }
        }
    }
}
