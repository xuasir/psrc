use crate::mods::session::gating::should_accept_transport_event;
use crate::mods::session::mapping::{map_event_to_signal, map_signal_to_event};
use crate::mods::session::pump::pump_transport_events_from_source;
use crate::mods::session::registration_transport::TcpLanRegistrationTransport;
use crate::mods::session::{
    create_session_transport_event_bus, SessionProvider, SessionTransportEventSender,
    SessionTransportEventSource, SessionTransportIngress, TransportControlEvent,
};
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::AppHandle;

pub(super) struct RepositoryBackedSessionHostResolver {
    repository: Arc<dyn app_hosts::HostRepository>,
}

impl app_session::SessionHostResolver for RepositoryBackedSessionHostResolver {
    fn resolve_host(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, app_session::SessionError> {
        self.repository
            .get_host_by_id(host_id)
            .map_err(|error| match error {
                app_hosts::HostRepoError::NotFound(host_id) => {
                    app_session::SessionError::HostNotFound(host_id)
                }
                app_hosts::HostRepoError::InvalidDraft(message) => {
                    app_session::SessionError::InvalidOperation(message)
                }
                app_hosts::HostRepoError::Unavailable => app_session::SessionError::Unavailable,
            })
    }
}

type SessionDomain = app_session::SessionService<
    app_session::HostValidatingSessionAdapter<RepositoryBackedSessionHostResolver>,
>;

pub struct SessionService {
    pub(super) remote_pairing: Mutex<Option<app_core::CancellationToken>>,
    pub(super) remote_pairing_changed: std::sync::Condvar,
    pub(super) remote_pairing_snapshot: Mutex<Option<super::remote_pairing::RemotePairingSnapshot>>,
    pub(super) app_handle: AppHandle,
    pub(super) repository: Arc<dyn app_hosts::HostRepository>,
    pub(super) credential_store: Arc<dyn app_session::RegistrationCredentialStore>,
    pub(super) player: Arc<super::player::PlayerManager>,
    pub(super) media_pump_started: AtomicBool,
    domain: Arc<Mutex<SessionDomain>>,
    transport_event_source: Arc<Mutex<Box<dyn SessionTransportEventSource>>>,
    transport_event_pump_started: AtomicBool,
    registration_engine: Arc<dyn psengine_registry::RegistrationEngine>,
}

impl SessionService {
    pub fn new(app_handle: AppHandle, repository: Arc<dyn app_hosts::HostRepository>) -> Self {
        let (service, _sender) =
            Self::new_with_channel_transport_event_source(app_handle, repository);
        service
    }

    pub fn new_with_remote(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        client: Arc<psengine_remote::signaling::PsnClient>,
        config: app_session::remote::RemoteNetworkConfig,
    ) -> crate::error::AppResult<Self> {
        let service = Self::new(app_handle, repository);
        service.configure_remote(client, config)?;
        Ok(service)
    }

    pub fn new_with_channel_transport_event_source(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
    ) -> (Self, SessionTransportEventSender) {
        let (source, sender) = create_session_transport_event_bus();
        let service =
            Self::new_with_transport_event_source(app_handle, repository, Box::new(source));
        (service, sender)
    }

    pub fn new_with_transport_event_source(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        transport_event_source: Box<dyn SessionTransportEventSource>,
    ) -> Self {
        use tauri::Manager;
        let config_file = app_handle
            .path()
            .app_data_dir()
            .ok()
            .map(|directory| directory.join("streaming-settings.json"));
        Self::new_with_storage(
            app_handle,
            repository,
            transport_event_source,
            Arc::new(super::credentials::SystemRegistrationCredentialStore),
            config_file,
        )
    }

    /// 通过已有凭据端口与配置路径装配同一协议/播放器，宿主验收可隔离存储。
    pub(crate) fn new_with_storage(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        transport_event_source: Box<dyn SessionTransportEventSource>,
        credentials: Arc<dyn app_session::RegistrationCredentialStore>,
        config_file: Option<std::path::PathBuf>,
    ) -> Self {
        let resolver = RepositoryBackedSessionHostResolver {
            repository: Arc::clone(&repository),
        };
        let adapter = app_session::HostValidatingSessionAdapter::new(resolver);
        let sink = app_session::CredentialBackedRegistrationSink::new(
            Arc::clone(&repository),
            credentials.clone(),
        );
        let control_engine = psengine_ctrl::StatefulControlSessionEngine::new();
        let registration_engine = Arc::new(
            psengine_registry::StatefulRegistrationEngine::new_with_dependencies(
                Box::new(psengine_registry::RpRegistrationCryptoProvider::default()),
                Box::new(TcpLanRegistrationTransport::default()),
            ),
        );
        let domain = app_session::SessionService::new_with_dependencies(
            adapter,
            Box::new(registration_engine.clone()),
            Box::new(control_engine),
            Box::new(sink),
        )
        .with_media_engine(Box::new(psengine_takion::media::LanMediaEngine::default()));
        let player = Arc::new(super::player::PlayerManager::new(config_file));
        Self {
            app_handle,
            remote_pairing: Mutex::new(None),
            remote_pairing_changed: std::sync::Condvar::new(),
            remote_pairing_snapshot: Mutex::new(None),
            player,
            media_pump_started: AtomicBool::new(false),
            repository,
            credential_store: credentials,
            domain: Arc::new(Mutex::new(domain)),
            transport_event_source: Arc::new(Mutex::new(transport_event_source)),
            transport_event_pump_started: AtomicBool::new(false),
            registration_engine,
        }
    }

    pub fn pump_transport_events_once(&self) -> crate::error::AppResult<usize> {
        let protocol_events = self.poll_protocol_events_once()?;
        let mut source = self.transport_event_source.lock().map_err(|_| {
            crate::error::AppError::Internal("transport event source unavailable".to_string())
        })?;
        let injected_events = pump_transport_events_from_source(source.as_mut(), |event| {
            SessionTransportIngress::ingest_transport_event(self, event).map(|_| ())
        })?;
        Ok(protocol_events + injected_events)
    }

    pub fn spawn_transport_event_pump(
        self: &Arc<Self>,
        interval: Duration,
    ) -> Option<app_core::BackgroundTask> {
        if self
            .transport_event_pump_started
            .swap(true, Ordering::AcqRel)
        {
            return None;
        }
        let service = Arc::downgrade(self);
        Some(app_core::BackgroundTask::spawn(move |cancellation| {
            while !cancellation.is_cancelled() {
                let Some(service) = service.upgrade() else {
                    break;
                };
                if let Err(error) = service.pump_transport_events_once() {
                    log::warn!("session transport event pump failed: {}", error);
                }
                let delay = if service.player.is_active()
                    || service.get_snapshot().active_host_id.is_some()
                {
                    Duration::from_millis(4)
                } else {
                    interval
                };
                if cancellation.wait_cancelled(delay) {
                    break;
                }
            }
        }))
    }

    pub(super) fn with_domain<T>(
        &self,
        f: impl FnOnce(&mut SessionDomain) -> Result<T, app_session::SessionError>,
    ) -> crate::error::AppResult<T> {
        let mut guard = self.domain.lock().map_err(|_| {
            crate::error::AppError::Internal("session state unavailable".to_string())
        })?;
        f(&mut guard).map_err(Self::map_domain_error)
    }

    pub(super) fn emit_snapshot(&self, snapshot: app_core::SessionSnapshot) {
        if let Err(error) = crate::shell::runtime_logs::event(
            &self.app_handle,
            crate::shell::events::SESSION_UPDATED,
            snapshot,
        ) {
            log::warn!("failed to emit sessionUpdated: {}", error);
        }
    }

    pub(super) fn emit_registration(&self, event: app_core::RegistrationEvent) {
        if let Err(error) = crate::shell::runtime_logs::event(
            &self.app_handle,
            crate::shell::events::REGISTRATION_UPDATED,
            event,
        ) {
            log::warn!("failed to emit registrationUpdated: {}", error);
        }
    }

    pub(super) fn emit_hosts_updated(&self) {
        if let Err(error) = crate::shell::runtime_logs::event(
            &self.app_handle,
            crate::shell::events::HOSTS_UPDATED,
            self.repository.list_hosts(),
        ) {
            log::warn!(
                "failed to emit hostsUpdated from session service: {}",
                error
            );
        }
    }

    fn map_domain_error(error: app_session::SessionError) -> crate::error::AppError {
        match error {
            app_session::SessionError::Unavailable => {
                crate::error::AppError::Internal("session domain unavailable".to_string())
            }
            app_session::SessionError::HostNotFound(host_id) => {
                crate::error::AppError::NotFound(host_id)
            }
            app_session::SessionError::InvalidOperation(message) => {
                crate::error::AppError::InvalidParams(message)
            }
            app_session::SessionError::PreparationRequired(requirements) => {
                crate::error::AppError::InvalidParams(format!("主机准备需要完成：{requirements:?}"))
            }
            app_session::SessionError::RegistrationCancelled => {
                crate::error::AppError::RegistrationFailure {
                    kind: "cancelled".into(),
                    message: "配对已取消".into(),
                }
            }
            app_session::SessionError::RegistrationTimeout => {
                crate::error::AppError::RegistrationFailure {
                    kind: "timeout".into(),
                    message: "配对超时".into(),
                }
            }
            app_session::SessionError::RegistrationNetwork(message) => {
                crate::error::AppError::RegistrationFailure {
                    kind: "network".into(),
                    message,
                }
            }
            app_session::SessionError::RegistrationInvalidResponse(message) => {
                crate::error::AppError::RegistrationFailure {
                    kind: "protocol".into(),
                    message,
                }
            }
            app_session::SessionError::RegistrationStorage(message) => {
                crate::error::AppError::RegistrationFailure {
                    kind: "storage".into(),
                    message,
                }
            }
            app_session::SessionError::RegistrationRejected {
                status_code,
                application_reason,
                message,
            } => crate::error::AppError::RegistrationRejected {
                status_code,
                application_reason,
                message,
            },
        }
    }

    #[allow(dead_code)]
    pub(crate) fn ingest_transport_control_signal(
        &self,
        signal: psengine_ctrl::ControlSignal,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let snapshot = self.with_domain(|domain| Ok(domain.snapshot()))?;
        let Some(host_id) = snapshot.active_host_id.clone() else {
            return Ok(app_core::SessionActionResult {
                accepted: true,
                snapshot,
                registration_record: None,
                launch_request: None,
            });
        };
        SessionTransportIngress::ingest_transport_event(self, map_signal_to_event(signal, host_id))
    }

    fn ingest_transport_event_inner(
        &self,
        event: TransportControlEvent,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let snapshot = self.with_domain(|domain| Ok(domain.snapshot()))?;
        if !should_accept_transport_event(&snapshot, &event) {
            return Ok(app_core::SessionActionResult {
                accepted: true,
                snapshot,
                registration_record: None,
                launch_request: None,
            });
        }

        let signal = map_event_to_signal(event);
        let result = self.with_domain(|domain| domain.apply_protocol_control_signal(signal))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn parse_control_signal(
        signal_type: String,
        pin_incorrect: Option<bool>,
        reason: Option<String>,
    ) -> crate::error::AppResult<app_session::ControlSignalInput> {
        let mapped = match signal_type.as_str() {
            "loginPinRequested" => app_session::ControlSignalInput::LoginPinRequested {
                pin_incorrect: pin_incorrect.unwrap_or(false),
            },
            "authenticated" => app_session::ControlSignalInput::Authenticated,
            "transportInterrupted" => {
                let reason = reason.unwrap_or_default().trim().to_string();
                if reason.is_empty() {
                    return Err(crate::error::AppError::InvalidParams(
                        "applyControlSignal reason is required for transportInterrupted"
                            .to_string(),
                    ));
                }
                app_session::ControlSignalInput::TransportInterrupted { reason }
            }
            "transportRestored" => app_session::ControlSignalInput::TransportRestored,
            "disconnected" => app_session::ControlSignalInput::Disconnected { reason },
            other => {
                return Err(crate::error::AppError::InvalidParams(format!(
                    "applyControlSignal signalType is invalid: {other}"
                )));
            }
        };
        Ok(mapped)
    }
}

#[async_trait]
impl SessionTransportIngress for SessionService {
    fn ingest_transport_event(
        &self,
        event: TransportControlEvent,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        self.ingest_transport_event_inner(event)
    }
}

#[async_trait]
impl SessionProvider for SessionService {
    fn remote_pairing_snapshot(&self) -> Option<super::remote_pairing::RemotePairingSnapshot> {
        self.remote_pairing_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn remote_pairing_active(&self) -> bool {
        SessionService::remote_pairing_active(self)
    }
    fn cancel_remote_pairing(&self) {
        SessionService::cancel_remote_pairing(self);
    }
    async fn pair_remote(
        &self,
        host_id: String,
        device_id: String,
        client: Arc<psengine_remote::signaling::PsnClient>,
    ) -> crate::error::AppResult<()> {
        SessionService::pair_remote(self, host_id, device_id, client).await
    }
    fn configure_psn(
        &self,
        client: Arc<psengine_remote::signaling::PsnClient>,
    ) -> crate::error::AppResult<()> {
        self.configure_remote(client, app_session::remote::RemoteNetworkConfig::default())
    }
    fn clear_psn(&self) -> crate::error::AppResult<()> {
        self.with_domain(|domain| domain.clear_remote())
    }
    async fn clear_psn_after_cleanup(&self) -> crate::error::AppResult<()> {
        let cleanup = self.with_domain(|domain| Ok(domain.pending_remote_cleanup()))?;
        tauri::async_runtime::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            for item in cleanup {
                item.wait(deadline.saturating_duration_since(std::time::Instant::now()))
                    .map_err(crate::error::AppError::Internal)?;
            }
            Ok::<_, crate::error::AppError>(())
        })
        .await
        .map_err(|_| crate::error::AppError::Internal("远程清理任务结束异常".into()))??;
        self.clear_psn()
    }
    fn playback_snapshot(&self) -> super::player::PlaybackSnapshot {
        self.player.snapshot()
    }
    fn focus_player(&self) -> crate::error::AppResult<()> {
        SessionService::focus_player(self)
    }
    async fn start_streaming(
        &self,
        host_id: String,
        config: Option<super::player::PlayerConfig>,
        route: super::player::ConnectionRoute,
        device_id: Option<String>,
    ) -> crate::error::AppResult<super::player::PlaybackSnapshot> {
        SessionService::start_streaming(self, host_id, config, route, device_id).await
    }
    async fn configure_player(
        &self,
        generation: u64,
        config: super::player::PlayerConfig,
    ) -> crate::error::AppResult<super::player::PlaybackSnapshot> {
        SessionService::configure_player(self, generation, config).await
    }
    async fn player_action(
        &self,
        generation: u64,
        action: super::player::PlayerAction,
    ) -> crate::error::AppResult<super::player::PlaybackSnapshot> {
        SessionService::player_action(self, generation, action).await
    }
    fn get_snapshot(&self) -> app_core::SessionSnapshot {
        self.with_domain(|domain| Ok(domain.snapshot()))
            .unwrap_or(app_core::SessionSnapshot {
                control_ready: false,
                phase: app_core::SessionPhase::Error,
                active_host_id: None,
                pending_host_id: None,
                registration_host_id: None,
                recovery: app_core::SessionRecoverySnapshot {
                    interrupted: false,
                    resume_attempt: 0,
                    resume_attempt_limit: 3,
                    interruption_reason: None,
                },
                registration: app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Failed,
                    host_id: None,
                    updated_at: chrono::Utc::now().to_rfc3339(),
                    message: Some("Registration state unavailable".to_string()),
                },
                updated_at: chrono::Utc::now().to_rfc3339(),
                message: Some("Session state unavailable".to_string()),
            })
    }

    fn select_host(
        &self,
        host_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| Ok(domain.select_host(host_id)))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn start_registration(
        &self,
        host_id: String,
        input: psengine_registry::HostPreparationInput,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result =
            self.with_domain(|domain| domain.start_registration_with_input(host_id, input))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn prepare_registration(
        &self,
        host_id: String,
        input: psengine_registry::HostPreparationInput,
    ) -> crate::error::AppResult<psengine_registry::HostPreparation> {
        self.with_domain(|domain| domain.prepare_registration(&host_id, &input))
    }

    fn cancel_registration(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        self.registration_engine.request_cancel();
        let result = self.with_domain(|domain| Ok(domain.cancel_registration()))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn submit_registration_pin(
        &self,
        pin: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.submit_registration_pin(pin))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn submit_registration_credentials(
        &self,
        payload: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.submit_registration_credentials(payload))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn finalize_registration(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.finalize_registration());
        if result.is_err() {
            let snapshot = self.get_snapshot();
            self.emit_snapshot(snapshot.clone());
            self.emit_registration(app_core::RegistrationEvent {
                registration: snapshot.registration,
                session_phase: snapshot.phase,
            });
        }
        let result = result?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        if result.registration_record.is_some() {
            self.emit_hosts_updated();
        }
        Ok(result)
    }

    fn submit_control_login_pin(
        &self,
        pin: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.submit_control_login_pin(pin))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn apply_control_signal(
        &self,
        signal_type: String,
        pin_incorrect: Option<bool>,
        reason: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let signal = Self::parse_control_signal(signal_type, pin_incorrect, reason)?;
        let result = self.with_domain(|domain| domain.apply_control_signal(signal))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn poll_control_signal(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.poll_control_signal())?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn report_transport_interruption(
        &self,
        reason: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.report_transport_interruption(reason))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn resume_session(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.resume())?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn connect(&self, host_id: String) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.connect(host_id))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn configure_remote(
        &self,
        client: Arc<psengine_remote::signaling::PsnClient>,
        config: app_session::remote::RemoteNetworkConfig,
    ) -> crate::error::AppResult<()> {
        SessionService::configure_remote(self, client, config)
    }

    fn connect_remote(
        &self,
        host_id: String,
        device_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        SessionService::connect_remote(self, host_id, device_id)
    }

    fn disconnect(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| Ok(domain.disconnect()))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }
    fn request_registration_cancel(&self) {
        self.cancel_remote_pairing();
        self.registration_engine.request_cancel();
    }
    fn request_player_stop(&self) {
        self.player.request_stop();
    }
    fn request_player_stop_with_sleep(&self) {
        self.player.request_stop_with_sleep();
    }
    fn shutdown_control(&self) {
        SessionService::shutdown_control(self);
    }
}
