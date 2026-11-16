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
use tauri::{AppHandle, Emitter};

struct RepositoryBackedSessionHostResolver {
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

struct RepositoryBackedRegistrationRecordSink {
    repository: Arc<dyn app_hosts::HostRepository>,
}

impl app_session::RegistrationRecordSink for RepositoryBackedRegistrationRecordSink {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), app_session::SessionError> {
        self.repository
            .persist_registration_record(host_id, record)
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
    app_handle: AppHandle,
    repository: Arc<dyn app_hosts::HostRepository>,
    domain: Arc<Mutex<SessionDomain>>,
    // 预留给 transport 事件桥接入口使用。
    #[allow(dead_code)]
    control_signal_sink: psengine_ctrl::QueueControlSignalSink,
    transport_event_source: Arc<Mutex<Box<dyn SessionTransportEventSource>>>,
    transport_event_pump_started: AtomicBool,
}

impl SessionService {
    pub fn new(app_handle: AppHandle, repository: Arc<dyn app_hosts::HostRepository>) -> Self {
        let (service, _sender) =
            Self::new_with_channel_transport_event_source(app_handle, repository);
        service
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
        let resolver = RepositoryBackedSessionHostResolver {
            repository: Arc::clone(&repository),
        };
        let adapter = app_session::HostValidatingSessionAdapter::new(resolver);
        let sink = RepositoryBackedRegistrationRecordSink {
            repository: Arc::clone(&repository),
        };
        let (control_engine, control_signal_sink) =
            psengine_ctrl::StatefulControlSessionEngine::with_tcp_transports_and_signal_queue();
        let registration_engine =
            psengine_registry::StatefulRegistrationEngine::new_with_dependencies(
                Box::new(psengine_registry::PlaceholderRegistrationCryptoProvider),
                Box::new(TcpLanRegistrationTransport::default()),
            );
        let domain = app_session::SessionService::new_with_dependencies(
            adapter,
            Box::new(registration_engine),
            Box::new(control_engine),
            Box::new(sink),
        );
        Self {
            app_handle,
            repository,
            domain: Arc::new(Mutex::new(domain)),
            control_signal_sink,
            transport_event_source: Arc::new(Mutex::new(transport_event_source)),
            transport_event_pump_started: AtomicBool::new(false),
        }
    }

    pub fn pump_transport_events_once(&self) -> crate::error::AppResult<usize> {
        let mut source = self.transport_event_source.lock().map_err(|_| {
            crate::error::AppError::Internal("transport event source unavailable".to_string())
        })?;
        pump_transport_events_from_source(source.as_mut(), |event| {
            SessionTransportIngress::ingest_transport_event(self, event).map(|_| ())
        })
    }

    pub fn spawn_transport_event_pump(self: &Arc<Self>, interval: Duration) {
        if self
            .transport_event_pump_started
            .swap(true, Ordering::AcqRel)
        {
            return;
        }
        let service = Arc::clone(self);
        std::thread::spawn(move || loop {
            if let Err(error) = service.pump_transport_events_once() {
                log::warn!("session transport event pump failed: {}", error);
            }
            std::thread::sleep(interval);
        });
    }

    fn with_domain<T>(
        &self,
        f: impl FnOnce(&mut SessionDomain) -> Result<T, app_session::SessionError>,
    ) -> crate::error::AppResult<T> {
        let mut guard = self.domain.lock().map_err(|_| {
            crate::error::AppError::Internal("session state unavailable".to_string())
        })?;
        f(&mut guard).map_err(Self::map_domain_error)
    }

    fn emit_snapshot(&self, snapshot: app_core::SessionSnapshot) {
        if let Err(error) = self
            .app_handle
            .emit(crate::shell::events::SESSION_UPDATED, snapshot)
        {
            log::warn!("failed to emit sessionUpdated: {}", error);
        }
    }

    fn emit_registration(&self, event: app_core::RegistrationEvent) {
        if let Err(error) = self
            .app_handle
            .emit(crate::shell::events::REGISTRATION_UPDATED, event)
        {
            log::warn!("failed to emit registrationUpdated: {}", error);
        }
    }

    fn emit_hosts_updated(&self) {
        if let Err(error) = self.app_handle.emit(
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
        self.control_signal_sink
            .push_signal(signal)
            .map_err(|error| match error {
                psengine_ctrl::ControlProtocolError::InvalidRequest(message)
                | psengine_ctrl::ControlProtocolError::InvalidPhase(message) => {
                    crate::error::AppError::InvalidParams(message)
                }
                psengine_ctrl::ControlProtocolError::Unavailable => {
                    crate::error::AppError::Internal("control signal queue unavailable".to_string())
                }
            })?;
        let result = self.with_domain(|domain| domain.poll_control_signal())?;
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
    fn get_snapshot(&self) -> app_core::SessionSnapshot {
        self.with_domain(|domain| Ok(domain.snapshot()))
            .unwrap_or(app_core::SessionSnapshot {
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
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| domain.start_registration(host_id))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }

    fn cancel_registration(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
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
        let result = self.with_domain(|domain| domain.finalize_registration())?;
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

    fn disconnect(&self) -> crate::error::AppResult<app_core::SessionActionResult> {
        let result = self.with_domain(|domain| Ok(domain.disconnect()))?;
        self.emit_snapshot(result.snapshot.clone());
        self.emit_registration(app_core::RegistrationEvent {
            registration: result.snapshot.registration.clone(),
            session_phase: result.snapshot.phase.clone(),
        });
        Ok(result)
    }
}
