//! 仅远程配对的应用入口；与串流共用控制端口准备和注册。
use super::*;

/// 注册独占原控制端口。外层 future 提前结束时也通知阻塞任务释放它。
#[derive(Default)]
struct StopRegistrationOnDrop(CancellationToken);

impl Drop for StopRegistrationOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RemotePairingStage {
    Opening = 1,
    Connecting = 2,
    Registering = 3,
    Cleaning = 4,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePairingError {
    InvalidTarget,
    Authorization,
    Identity,
    Timeout,
    Rejected,
    Cancelled,
    Cleanup,
    Service(u16),
    Failed,
}
impl RemotePairingError {
    pub(super) fn from_remote(error: &psengine_remote::RemoteError) -> Self {
        use psengine_remote::RemoteError::*;
        match error {
            Authorization => Self::Authorization,
            Identity => Self::Identity,
            Timeout(_) => Self::Timeout,
            SignalRejected(_) => Self::Rejected,
            Service(status) => Self::Service(*status),
            Cancelled => Self::Cancelled,
            MappingCleanup { .. } | CleanupPending { .. } | CreationStorage(_) => Self::Cleanup,
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_preserves_service_status_separately_from_console_rejection() {
        assert_eq!(
            RemotePairingError::from_remote(&psengine_remote::RemoteError::Service(403)),
            RemotePairingError::Service(403)
        );
        assert_eq!(
            RemotePairingError::from_remote(&psengine_remote::RemoteError::SignalRejected(12)),
            RemotePairingError::Rejected
        );
    }
}
impl From<psengine_registry::RegistrationProtocolError> for RemoteFailure {
    fn from(error: psengine_registry::RegistrationProtocolError) -> Self {
        use psengine_registry::RegistrationProtocolError::*;
        let code = match &error {
            Cancelled => RemotePairingError::Cancelled,
            Timeout => RemotePairingError::Timeout,
            TransportRejected { .. } => RemotePairingError::Rejected,
            _ => RemotePairingError::Failed,
        };
        Self {
            reason: error.to_string(),
            cleanup: false,
            start_unconfirmed: false,
            code,
        }
    }
}
impl RemoteConnector {
    /// 凭据成功交换后结束本次会话，所有失败分支执行相同资源回收。
    pub async fn pair_only(
        &self,
        target: RemoteTarget,
        token: &CancellationToken,
        progress: &(dyn Fn(RemotePairingStage) + Send + Sync),
    ) -> Result<psengine_registry::RegistrationArtifact, RemotePairingError> {
        target
            .validate()
            .map_err(|_| RemotePairingError::InvalidTarget)?;
        let deadline = Instant::now() + self.config.prepare_timeout;
        progress(RemotePairingStage::Opening);
        let connector = self
            .with_discovered_mapping(deadline, token)
            .await
            .map_err(|error| error.code)?;
        let mut session = PsnSession::open_with_history(
            self.client.clone(),
            target.profile.platform(),
            target.device,
            self.config.signal.clone(),
            deadline,
            token,
            &self.creation_history,
        )
        .await
        .map_err(|e| RemotePairingError::from_remote(&e))?;
        let mut leases = Vec::new();
        let result = connector
            .register_control(
                &target,
                &mut session,
                &mut leases,
                token,
                deadline,
                progress,
            )
            .await;
        let artifact = result.map(|(registered, _)| registered.artifact);
        progress(RemotePairingStage::Cleaning);
        let (closed, released) = tokio::join!(session.close(), release(&mut leases));
        if closed.is_err() || released.is_err() {
            return Err(RemotePairingError::Cleanup);
        }
        if token.is_cancelled() {
            return Err(RemotePairingError::Cancelled);
        }
        artifact.map_err(|e| e.code)
    }
    pub(super) async fn register_control(
        &self,
        target: &RemoteTarget,
        session: &mut PsnSession,
        leases: &mut Vec<MappingLease>,
        token: &CancellationToken,
        deadline: Instant,
        progress: &(dyn Fn(RemotePairingStage) + Send + Sync),
    ) -> Result<
        (
            psengine_registry::remote::RemoteRegistrationResult,
            ProbeIdentity,
        ),
        RemoteFailure,
    > {
        let identity = ProbeIdentity::random().map_err(|e| e.to_string())?;
        let prepared = session
            .prepare_udp(
                identity.clone(),
                self.config.addresses.clone(),
                &self.config.holepunch,
                self.config.mapping.clone(),
                deadline,
                token,
            )
            .await
            .map_err(RemoteFailure::from)?;
        if let Err(error) = session.start(deadline, token).await {
            prepared.close().await.map_err(RemoteFailure::from)?;
            return Err(error.into());
        }
        progress(RemotePairingStage::Connecting);
        let control = session
            .establish_prepared_udp(
                RemotePort::Control,
                prepared,
                &self.config.holepunch,
                deadline,
                token,
            )
            .await
            .map_err(RemoteFailure::from)?;
        let (socket, lease) = control.into_std().await.map_err(RemoteFailure::from)?;
        leases.extend(lease);
        progress(RemotePairingStage::Registering);
        if token.is_cancelled() {
            return Err(psengine_remote::RemoteError::Cancelled.into());
        }
        let request = psengine_registry::remote::RemoteRegistrationRequest {
            host_id: target.host_id.clone(),
            profile: target.profile,
            account_id: psengine_registry::AccountId::from_psn_account(self.client.account_id())
                .map_err(|e| e.to_string())?,
            data: session.registration_data().map_err(|e| e.to_string())?,
        };
        let registration_deadline = deadline.min(Instant::now() + self.config.registration_timeout);
        let stop_registration = StopRegistrationOnDrop::default();
        let registration_token = stop_registration.0.clone();
        let config = self.config.rudp.clone();
        let mut registration = self.runtime.spawn_blocking(move || {
            psengine_registry::remote::register(
                socket,
                request,
                config,
                registration_deadline,
                &registration_token,
            )
        });
        let failure = loop {
            if token.is_cancelled() {
                break psengine_remote::RemoteError::Cancelled.into();
            }
            tokio::select! {
                result = &mut registration => {
                    let registered = result.map_err(|e| format!("远程注册任务：{e}"))??;
                    return Ok((registered, identity));
                }
                _ = tokio::time::sleep(Duration::from_millis(10)) => {},
            }
            if let Err(error) = renew(leases, token).await {
                break error.into();
            }
            if let Err(error) = session
                .poll_during(registration_deadline, Duration::from_millis(40), token)
                .await
            {
                break error.into();
            }
        };
        // 保留外层取消状态和中断原因，等注册退出后再释放映射。
        drop(stop_registration);
        let _ = registration.await;
        Err(failure)
    }
}
