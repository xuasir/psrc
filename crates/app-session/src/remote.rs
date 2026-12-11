//! 宿主运行时中的远程生命周期；规格见 docs/protocol/psn-signaling.md。
use app_core::{CancellationToken, RemotePlayProtocolProfile as Profile};
mod pairing;
pub use pairing::{RemotePairingError, RemotePairingStage};
use psengine_remote::{
    holepunch::{HolePunchConfig, MappingLease, PortMappingProvider, ProbeIdentity},
    rudp,
    signaling::{CreationHistory, PsnClient, PsnSession, RemotePort, SignalConfig},
};
use std::{
    net::{IpAddr, UdpSocket},
    sync::{mpsc, Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::mpsc as async_mpsc};

struct RemoteFailure {
    reason: String,
    cleanup: bool,
    start_unconfirmed: bool,
    code: RemotePairingError,
}
impl From<String> for RemoteFailure {
    fn from(reason: String) -> Self {
        Self {
            reason,
            cleanup: false,
            start_unconfirmed: false,
            code: RemotePairingError::Failed,
        }
    }
}
impl From<&str> for RemoteFailure {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}
impl From<psengine_remote::RemoteError> for RemoteFailure {
    fn from(error: psengine_remote::RemoteError) -> Self {
        let cleanup = matches!(
            error,
            psengine_remote::RemoteError::MappingCleanup { .. }
                | psengine_remote::RemoteError::CleanupPending { .. }
                | psengine_remote::RemoteError::CreationStorage(_)
        );
        let code = RemotePairingError::from_remote(&error);
        let reason = match error.psn_reason() {
            Some(code) => format!("{error}; psn_reason={code}"),
            None => error.to_string(),
        };
        Self {
            reason,
            cleanup,
            start_unconfirmed: error.console_start_unconfirmed(),
            code,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteTarget {
    pub host_id: String,
    pub profile: Profile,
    pub device: Option<[u8; 32]>,
}
impl RemoteTarget {
    fn validate(&self) -> Result<(), String> {
        if self.host_id.trim().is_empty()
            || self.host_id.len() > 256
            || self.host_id.chars().any(char::is_control)
            || !matches!(self.profile, Profile::Ps4V10 | Profile::Ps5V1)
            || self.profile == Profile::Ps5V1 && self.device.is_none()
        {
            return Err("远程连接需要主机ID、现代协议分档和PS5设备ID".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct RemoteNetworkConfig {
    pub signal: SignalConfig,
    pub holepunch: HolePunchConfig,
    pub rudp: rudp::Config,
    pub addresses: Vec<IpAddr>,
    pub mapping: Option<Arc<dyn PortMappingProvider>>,
    pub discover_mapping: bool,
    pub prepare_timeout: Duration,
    pub registration_timeout: Duration,
}
impl Default for RemoteNetworkConfig {
    fn default() -> Self {
        Self {
            signal: SignalConfig::default(),
            holepunch: HolePunchConfig::default(),
            rudp: rudp::Config::default(),
            addresses: Vec::new(),
            mapping: None,
            discover_mapping: true,
            prepare_timeout: Duration::from_secs(90),
            registration_timeout: Duration::from_secs(30),
        }
    }
}
pub use psengine_remote::signaling::{RemoteLogContext, REMOTE_LOG_CONTEXT};

#[derive(Clone)]
pub struct RemoteConnector {
    runtime: Handle,
    client: Arc<PsnClient>,
    creation_history: CreationHistory,
    config: RemoteNetworkConfig,
    log_context: Option<RemoteLogContext>,
}
impl RemoteConnector {
    async fn with_discovered_mapping(
        &self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self, RemoteFailure> {
        let mut connector = self.clone();
        if connector.config.mapping.is_some() || !connector.config.discover_mapping {
            return Ok(connector);
        }
        let interface = if connector.config.addresses.is_empty() {
            std::net::Ipv4Addr::UNSPECIFIED
        } else {
            let Some(interface) =
                connector
                    .config
                    .addresses
                    .iter()
                    .find_map(|address| match address {
                        IpAddr::V4(address)
                            if !address.is_loopback() && !address.is_unspecified() =>
                        {
                            Some(*address)
                        }
                        _ => None,
                    })
            else {
                return Ok(connector);
            };
            interface
        };
        match psengine_remote::holepunch::upnp::UpnpGateway::discover(interface, deadline, token)
            .await
        {
            Ok(gateway) => connector.config.mapping = Some(Arc::new(gateway)),
            Err(psengine_remote::RemoteError::Cancelled) => {
                return Err(psengine_remote::RemoteError::Cancelled.into())
            }
            Err(error) => log::info!("UPnP发现结束，继续STUN候选：{error}"),
        }
        Ok(connector)
    }
    fn describe_psn_failure(&self, reason: &str, code: RemotePairingError) -> String {
        let status = match code {
            RemotePairingError::Service(status) => status,
            RemotePairingError::Authorization => 401,
            _ => return reason.to_owned(),
        };
        match self
            .client
            .last_failure()
            .filter(|failure| failure.status == status)
        {
            Some(failure) => format!(
                "{reason}; interface={} http={} service_code={} response={}",
                failure.operation,
                failure.status,
                failure.service_code.as_deref().unwrap_or("unknown"),
                failure.response_kind
            ),
            None => reason.to_owned(),
        }
    }
    fn describe_open_failure(&self, error: &psengine_remote::RemoteError) -> String {
        use psengine_remote::RemoteError::*;
        let mut cause = error;
        while let CleanupPending { cause: inner, .. } = cause {
            cause = inner;
        }
        let reason =
            self.describe_psn_failure(&error.to_string(), RemotePairingError::from_remote(cause));
        match cause.psn_reason() {
            Some(code) => format!("{reason}; psn_reason={code}"),
            None => reason,
        }
    }
    pub fn new(
        runtime: Handle,
        client: Arc<PsnClient>,
        config: RemoteNetworkConfig,
    ) -> Result<Self, String> {
        config.signal.validate().map_err(|e| e.to_string())?;
        config.holepunch.validate().map_err(|e| e.to_string())?;
        config.rudp.validate().map_err(|e| e.to_string())?;
        if config.addresses.len() > 16
            || [config.prepare_timeout, config.registration_timeout]
                .iter()
                .any(|d| d.is_zero() || *d > Duration::from_secs(120))
        {
            return Err("远程准备预算".into());
        }
        Ok(Self {
            runtime,
            creation_history: CreationHistory::before_connection(&client),
            client,
            config,
            log_context: None,
        })
    }
    pub fn with_log_context(mut self, context: Option<RemoteLogContext>) -> Self {
        self.log_context = context;
        self
    }
    pub fn rudp_config(&self) -> rudp::Config {
        self.config.rudp.clone()
    }
    pub(crate) fn start(&self, target: RemoteTarget) -> Result<RemoteTask, String> {
        target.validate()?;
        let token = CancellationToken::default();
        let (commands, receiver) = async_mpsc::channel(2);
        let (events, output) = mpsc::sync_channel(4);
        let cleanup = RemoteCleanup::default();
        let completion = CompletionGuard(cleanup.clone());
        let worker_token = token.clone();
        let connector = self.clone();
        self.runtime.spawn(
            REMOTE_LOG_CONTEXT.scope(self.log_context.clone(), async move {
                let result = connector
                    .run(target, &worker_token, receiver, &events)
                    .await;
                if let Err(reason) = &result {
                    log::warn!("远程生命周期结束：{reason}");
                    if !worker_token.is_cancelled() {
                        let _ = events.try_send(RemoteEvent::Failed(reason.clone()));
                    }
                }
                completion.finish(result);
            }),
        );
        Ok(RemoteTask {
            token,
            commands,
            events: output,
            cleanup,
        })
    }
    async fn run(
        &self,
        target: RemoteTarget,
        token: &CancellationToken,
        mut commands: async_mpsc::Receiver<()>,
        events: &mpsc::SyncSender<RemoteEvent>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + self.config.prepare_timeout;
        let connector = match self.with_discovered_mapping(deadline, token).await {
            Ok(connector) => connector,
            Err(error) if error.code == RemotePairingError::Cancelled && token.is_cancelled() => {
                return Ok(())
            }
            Err(error) => return Err(error.reason),
        };
        let opened = PsnSession::open_with_history(
            self.client.clone(),
            target.profile.platform(),
            target.device,
            self.config.signal.clone(),
            deadline,
            token,
            &self.creation_history,
        )
        .await;
        let mut session = match opened {
            Ok(session) => session,
            Err(psengine_remote::RemoteError::Cancelled) if token.is_cancelled() => return Ok(()),
            Err(error) => {
                let reason = self.describe_open_failure(&error);
                if RemotePairingError::from_remote(&error) == RemotePairingError::Cleanup {
                    return Err(reason);
                }
                // 创建已明确结束且资源已释放，连接失败单独交给状态机。
                log::warn!("远程会话准备失败：{reason}");
                if !token.is_cancelled() {
                    let _ = events.try_send(RemoteEvent::Failed(reason));
                }
                return Ok(());
            }
        };
        let mut leases = Vec::with_capacity(2);
        let result = connector
            .run_session(
                &target,
                &mut session,
                &mut leases,
                token,
                &mut commands,
                events,
                deadline,
            )
            .await;
        let failure = result.err();
        if let Some(error) = &failure {
            if !token.is_cancelled() {
                let reason = self.describe_psn_failure(&error.reason, error.code);
                log::warn!("PSN远程会话失败：stage=remote_session_failed cause={reason}");
                let _ = events.try_send(if error.start_unconfirmed {
                    RemoteEvent::StartUnconfirmed(reason)
                } else {
                    RemoteEvent::Failed(reason)
                });
            }
        }
        // 同时释放两个租约与成员，结束确认覆盖全部有限清理。
        let (closed, released) = tokio::join!(session.close(), async {
            let count = leases.len().min(1);
            let (first, rest) = leases.split_at_mut(count);
            tokio::join!(release(first), release(rest))
        });
        let cleanup_result = failure
            .filter(|error| error.cleanup)
            .map_or(Ok(()), |error| Err(error.reason))
            .and(
                closed
                    .map_err(|e| e.to_string())
                    .and(released.0)
                    .and(released.1),
            );
        cleanup_result
    }
    async fn run_session(
        &self,
        target: &RemoteTarget,
        session: &mut PsnSession,
        leases: &mut Vec<MappingLease>,
        token: &CancellationToken,
        commands: &mut async_mpsc::Receiver<()>,
        events: &mpsc::SyncSender<RemoteEvent>,
        deadline: Instant,
    ) -> Result<(), RemoteFailure> {
        let (registered, identity) = self
            .register_control(target, session, leases, token, deadline, &|_| {})
            .await?;
        if token.is_cancelled() {
            return Ok(());
        }
        events
            .try_send(RemoteEvent::ControlPrepared(registered))
            .map_err(|_| "远程控制结果队列已关闭或满载".to_string())?;
        let mut data_started = false;
        loop {
            if token.is_cancelled() {
                return Ok(());
            }
            match commands.try_recv() {
                Ok(()) if !data_started => {
                    data_started = true;
                    let data_token = CancellationToken::default();
                    let prepare = self.prepare(
                        session,
                        RemotePort::Data,
                        identity.clone(),
                        Instant::now() + self.config.prepare_timeout,
                        &data_token,
                    );
                    tokio::pin!(prepare);
                    let data = loop {
                        tokio::select! {
                            result = &mut prepare => break result?,
                            _ = tokio::time::sleep(Duration::from_millis(100)) => {
                                let renewed = renew(leases, token).await;
                                if token.is_cancelled() || renewed.is_err() {
                                    data_token.cancel();
                                    match prepare.await {
                                        Ok(data) => data.close().await.map_err(RemoteFailure::from)?,
                                        Err(error) if error.cleanup => return Err(error),
                                        Err(_) => {},
                                    }
                                    renewed?;
                                    return Ok(());
                                }
                            },
                        }
                    };
                    let (socket, lease) = data.into_std().await.map_err(RemoteFailure::from)?;
                    leases.extend(lease);
                    if token.is_cancelled() {
                        return Ok(());
                    }
                    events
                        .try_send(RemoteEvent::DataPrepared(socket))
                        .map_err(|_| "远程数据结果队列已关闭或满载".to_string())?;
                }
                Ok(()) => return Err("数据端口协商已启动".into()),
                Err(async_mpsc::error::TryRecvError::Disconnected) => return Ok(()),
                Err(async_mpsc::error::TryRecvError::Empty) => {}
            }
            renew(leases, token).await?;
            session
                .poll_during(
                    Instant::now() + self.config.signal.stage_timeout,
                    Duration::from_millis(40),
                    token,
                )
                .await
                .map_err(RemoteFailure::from)?;
        }
    }
    async fn prepare(
        &self,
        session: &mut PsnSession,
        port: RemotePort,
        identity: ProbeIdentity,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<psengine_remote::holepunch::PunchedSocket, RemoteFailure> {
        session
            .establish_udp(
                port,
                identity,
                self.config.addresses.clone(),
                self.config.holepunch.clone(),
                self.config.mapping.clone(),
                deadline,
                token,
            )
            .await
            .map_err(RemoteFailure::from)
    }
}
async fn renew(leases: &mut [MappingLease], token: &CancellationToken) -> Result<(), String> {
    for lease in leases {
        lease
            .renew_if_due(
                Instant::now(),
                Instant::now() + Duration::from_secs(3),
                token,
            )
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
async fn release(leases: &mut [MappingLease]) -> Result<(), String> {
    let mut result = Ok(());
    for lease in leases {
        result = result.and(lease.release().await.map_err(|e| e.to_string()));
    }
    result
}
pub(crate) enum RemoteEvent {
    ControlPrepared(psengine_registry::remote::RemoteRegistrationResult),
    DataPrepared(UdpSocket),
    StartUnconfirmed(String),
    Failed(String),
}
pub(crate) struct RemoteTask {
    pub token: CancellationToken,
    commands: async_mpsc::Sender<()>,
    events: mpsc::Receiver<RemoteEvent>,
    cleanup: RemoteCleanup,
}
impl RemoteTask {
    pub fn request_data(&self) -> Result<(), String> {
        self.commands
            .try_send(())
            .map_err(|_| "远程数据准备入口已关闭或满载".into())
    }
    pub fn poll(&self) -> Option<RemoteEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(RemoteEvent::Failed("远程后台事件入口已结束".into()))
            }
        }
    }
    pub fn stop(self) -> RemoteCleanup {
        self.token.cancel();
        self.cleanup.clone()
    }
}
impl Drop for RemoteTask {
    fn drop(&mut self) {
        self.token.cancel();
    }
}
/// 断开先取出此确认对象，宿主在领域锁外等待有限清理。
#[derive(Clone, Default)]
pub struct RemoteCleanup {
    state: Arc<(Mutex<Option<Result<(), String>>>, Condvar)>,
}
impl RemoteCleanup {
    pub fn finished(&self) -> bool {
        self.state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
    pub fn wait(&self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(result) = &*state {
                return result.clone();
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err("远程资源清理等待超时".into());
            }
            state = self
                .state
                .1
                .wait_timeout(state, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
struct CompletionGuard(RemoteCleanup);
impl CompletionGuard {
    fn finish(self, result: Result<(), String>) {
        *self.0.state.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        self.0.state.1.notify_all();
    }
}
impl Drop for CompletionGuard {
    fn drop(&mut self) {
        let mut state = self.0.state.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.is_none() {
            *state = Some(Err("远程后台任务提前结束".into()));
        }
        self.0.state.1.notify_all();
    }
}
