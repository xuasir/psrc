//! 桌面复用 iOS 的实时 DDP 准备；等待在独立任务中，可由暂停/退出取消。
use super::{worker::PlayerState, ConnectionRoute, PlaybackPhase};
use crate::{
    error::{AppError, AppResult},
    mods::session::SessionService,
    shell::runtime_logs,
};
use app_session::RegistrationRecordSink;
use psengine_discovery::{DdpPowerState, DirectHostPreparationEvent, DiscoveryProtocol};
use serde_json::json;
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Connection {
    Start,
    Resume,
}

pub(super) struct Pending {
    connection: Connection,
    result: mpsc::Receiver<AppResult<()>>,
    _task: app_core::BackgroundTask,
}
impl Pending {
    fn start(
        service: &SessionService,
        host_id: String,
        generation: u64,
        connection: Connection,
    ) -> Self {
        let repository = service.repository.clone();
        let credentials = service.credential_store.clone();
        let (sender, result) = mpsc::channel();
        let task = app_core::BackgroundTask::spawn(move |token| {
            let prepared = prepare(repository, credentials, &host_id, generation, &token);
            runtime_logs::record(
                "player.direct-preparation",
                "player",
                json!({
                    "generation":generation, "stage":if prepared.is_ok() {"prepared"} else {"failed"},
                    "fault":prepared.as_ref().err().map(runtime_logs::failure_summary)
                }),
            );
            let _ = sender.send(prepared);
        });
        Self {
            connection,
            result,
            _task: task,
        }
    }
    fn poll(&self) -> Option<AppResult<()>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(AppError::Internal("主机准备任务已结束".into())))
            }
        }
    }
}

fn prepare(
    repository: Arc<dyn app_hosts::HostRepository>,
    credentials: Arc<dyn app_session::RegistrationCredentialStore>,
    host_id: &str,
    generation: u64,
    token: &app_core::CancellationToken,
) -> AppResult<()> {
    if token.is_cancelled() {
        return Err(AppError::Internal("主机准备已取消".into()));
    }
    let host = repository
        .get_host_by_id(host_id)
        .map_err(|_| AppError::NotFound(host_id.into()))?;
    let address = app_core::HostAddress::parse(host.address.as_deref().unwrap_or_default())
        .map_err(|error| AppError::InvalidParams(error.to_string()))?;
    let metadata = host
        .registration_record
        .as_ref()
        .ok_or_else(|| AppError::InvalidParams("直连需要已保存的配对凭据".into()))?;
    let record = app_session::CredentialBackedRegistrationSink::new(repository, credentials)
        .resolve_registration_record(metadata)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let platform = record
        .target
        .as_ref()
        .map(|target| target.profile.platform())
        .unwrap_or(host.platform);
    let protocol = match platform {
        app_core::HostPlatform::Ps5 => DiscoveryProtocol::Ps5,
        app_core::HostPlatform::Ps4 => DiscoveryProtocol::Ps4,
        _ => return Err(AppError::InvalidParams("直连需要明确的主机平台".into())),
    };
    psengine_discovery::prepare_direct_host(
        &address,
        protocol,
        &record.rp_regist_key,
        Instant::now() + Duration::from_secs(20),
        token,
        &|progress| {
            let stage = match progress {
                DirectHostPreparationEvent::Probed(DdpPowerState::Standby) => "hostStandby",
                DirectHostPreparationEvent::Probed(DdpPowerState::Ready) => "hostReady",
                DirectHostPreparationEvent::Probed(DdpPowerState::Unknown) => "hostUnknown",
                DirectHostPreparationEvent::WakeSubmitted => "wakeSubmitted",
            };
            runtime_logs::record(
                "player.direct-preparation",
                "player",
                json!({"generation":generation, "stage":stage}),
            );
        },
    )
    .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(())
}

impl PlayerState {
    pub(super) fn connect(
        &mut self,
        service: &SessionService,
        connection: Connection,
    ) -> AppResult<()> {
        self.preparing.take();
        if self.snapshot.route == ConnectionRoute::Direct {
            self.snapshot.phase = match connection {
                Connection::Start => PlaybackPhase::Connecting,
                Connection::Resume => PlaybackPhase::Recovering,
            };
            self.preparing = Some(Pending::start(
                service,
                self.snapshot.host_id.clone().unwrap(),
                self.snapshot.generation,
                connection,
            ));
            service
                .player
                .publish(&service.app_handle, self.snapshot.clone());
            Ok(())
        } else {
            self.establish(service, connection)
        }
    }

    pub(super) fn poll_connection(&mut self, service: &SessionService) -> AppResult<bool> {
        let Some(pending) = self.preparing.as_ref() else {
            return Ok(true);
        };
        let Some(prepared) = pending.poll() else {
            return Ok(false);
        };
        let connection = self.preparing.take().unwrap().connection;
        let result = prepared.and_then(|_| self.establish(service, connection));
        let interrupted = matches!(connection, Connection::Resume)
            && service.with_domain(|domain| Ok(domain.snapshot().recovery.interrupted))?;
        match (connection, result) {
            (Connection::Resume, Err(error)) if interrupted => self.warning(error),
            (_, result) => result?,
        }
        Ok(true)
    }

    fn establish(&self, service: &SessionService, connection: Connection) -> AppResult<()> {
        service.with_domain(|domain| {
            let host_id = self.snapshot.host_id.clone().unwrap();
            if matches!(connection, Connection::Resume) {
                let snapshot = domain.snapshot();
                if self.snapshot.route == ConnectionRoute::Direct
                    && !snapshot.recovery.interrupted
                    && matches!(
                        snapshot.phase,
                        app_core::SessionPhase::Idle | app_core::SessionPhase::Error
                    )
                {
                    domain.disconnect();
                    return domain.connect(host_id).map(|_| ());
                }
                return domain.resume().map(|_| ());
            }
            match self.snapshot.route {
                ConnectionRoute::Direct => domain.connect(host_id).map(|_| ()),
                ConnectionRoute::Psn => {
                    let device = self
                        .snapshot
                        .device_id
                        .as_deref()
                        .map(psengine_remote::signaling::device_id)
                        .transpose()
                        .map_err(|error| {
                            app_session::SessionError::InvalidOperation(error.to_string())
                        })?;
                    domain.connect_remote(host_id, device).map(|_| ())
                }
            }
        })
    }
}
