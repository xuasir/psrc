mod control;
mod media;
mod registration;
mod remote;

use crate::{
    ControlSignalInput, RegistrationRecordSink, SessionAdapter, SessionAdapterExt, SessionError,
};

pub struct SessionService<A: SessionAdapter> {
    adapter: A,
    clock: app_core::ClockRef,
    registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
    control_engine: Box<dyn psengine_ctrl::ControlSessionEngine>,
    registration_sink: Box<dyn RegistrationRecordSink>,
    snapshot: app_core::SessionSnapshot,
    latest_registration_record: Option<app_core::HostRegistrationRecord>,
    latest_launch_request: Option<app_core::SessionLaunchRequest>,
    control_events: std::collections::VecDeque<psengine_ctrl::ControlEventRecord>,
    control_event_revision: u64,
    pending_login_pin: Option<bool>,
    media_engine: Box<dyn psengine_takion::media::MediaEngine>,
    media_video: psengine_takion::launch::VideoOptions,
    media_probe: Option<psengine_takion::senkusha::ProbeResult>,
    media_info: Option<psengine_takion::protocol::StreamInfo>,
    remote_connector: Option<crate::remote::RemoteConnector>,
    remote: Option<remote::RemoteState>,
    remote_retiring: Vec<crate::remote::RemoteCleanup>,
}

impl<A: SessionAdapter> Drop for SessionService<A> {
    fn drop(&mut self) {
        if let Some(remote) = self.remote.take() {
            drop(remote);
        }
        self.media_engine.stop();
        let _ = self
            .control_engine
            .execute(psengine_ctrl::ControlSessionCommand::Disconnect);
    }
}

impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    pub fn new(adapter: A) -> Self {
        Self::new_with_dependencies(
            adapter,
            Box::new(psengine_registry::StatefulRegistrationEngine::new()),
            Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
            Box::new(crate::adapter::UnavailableRegistrationRecordSink),
        )
    }

    pub fn new_with_registration_engine(
        adapter: A,
        registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
    ) -> Self {
        Self::new_with_dependencies(
            adapter,
            registration_engine,
            Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
            Box::new(crate::adapter::UnavailableRegistrationRecordSink),
        )
    }

    pub fn new_with_dependencies(
        adapter: A,
        registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
        control_engine: Box<dyn psengine_ctrl::ControlSessionEngine>,
        registration_sink: Box<dyn RegistrationRecordSink>,
    ) -> Self {
        Self::new_with_clock(
            adapter,
            registration_engine,
            control_engine,
            registration_sink,
            app_core::system_clock(),
        )
    }

    pub fn new_with_clock(
        adapter: A,
        registration_engine: Box<dyn psengine_registry::RegistrationEngine>,
        control_engine: Box<dyn psengine_ctrl::ControlSessionEngine>,
        registration_sink: Box<dyn RegistrationRecordSink>,
        clock: app_core::ClockRef,
    ) -> Self {
        Self {
            clock: std::sync::Arc::clone(&clock),
            adapter,
            registration_engine,
            control_engine,
            registration_sink,
            snapshot: app_core::SessionSnapshot {
                phase: app_core::SessionPhase::Idle,
                control_ready: false,
                active_host_id: None,
                pending_host_id: None,
                registration_host_id: None,
                registration: app_core::RegistrationSnapshot {
                    phase: app_core::RegistrationPhase::Idle,
                    host_id: None,
                    updated_at: clock.now_rfc3339(),
                    message: Some("Registration flow idle".to_string()),
                },
                recovery: app_core::SessionRecoverySnapshot {
                    interrupted: false,
                    resume_attempt: 0,
                    resume_attempt_limit: 3,
                    interruption_reason: None,
                },
                updated_at: clock.now_rfc3339(),
                message: Some("Session control plane ready".to_string()),
            },
            latest_registration_record: None,
            latest_launch_request: None,
            control_events: std::collections::VecDeque::new(),
            control_event_revision: 0,
            pending_login_pin: None,
            media_engine: Box::new(psengine_takion::media::DisabledMediaEngine),
            media_video: psengine_takion::launch::VideoOptions::default(),
            media_probe: None,
            media_info: None,
            remote_connector: None,
            remote: None,
            remote_retiring: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> app_core::SessionSnapshot {
        self.snapshot.clone()
    }

    pub fn registration_snapshot(&self) -> app_core::RegistrationSnapshot {
        self.snapshot.registration.clone()
    }

    pub fn select_host(&mut self, host_id: Option<String>) -> app_core::SessionActionResult {
        self.snapshot.pending_host_id = host_id;
        self.snapshot.message = Some("Host selected for next control action".to_string());
        self.bump_updated_at();
        self.accepted()
    }

    pub fn registration_event(&self) -> app_core::RegistrationEvent {
        app_core::RegistrationEvent {
            registration: self.registration_snapshot(),
            session_phase: self.snapshot.phase.clone(),
        }
    }

    fn accepted(&self) -> app_core::SessionActionResult {
        app_core::SessionActionResult {
            accepted: true,
            snapshot: self.snapshot(),
            registration_record: self
                .latest_registration_record
                .as_ref()
                .map(app_core::HostRegistrationRecord::public_metadata),
            launch_request: None,
        }
    }

    fn bump_updated_at(&mut self) {
        let now = self.clock.now_rfc3339();
        self.snapshot.updated_at = now.clone();
        self.snapshot.registration.updated_at = now;
    }
}
