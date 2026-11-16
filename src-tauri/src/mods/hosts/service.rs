use crate::mods::hosts::pump::pump_host_discovery_events_from_source;
use crate::mods::hosts::HostsProvider;
use crate::mods::hosts::{
    create_host_discovery_event_bus, HostDiscoveryEvent, HostDiscoveryEventSender,
    HostDiscoveryEventSource,
};
use async_trait::async_trait;
use chrono::Utc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub struct HostsService {
    app_handle: AppHandle,
    repository: Arc<dyn app_hosts::HostRepository>,
    discovery_event_source: Arc<Mutex<Box<dyn HostDiscoveryEventSource>>>,
    discovery_pump_started: AtomicBool,
}

impl HostsService {
    pub fn new(app_handle: AppHandle, repository: Arc<dyn app_hosts::HostRepository>) -> Self {
        let (service, _sender) =
            Self::new_with_channel_discovery_event_source(app_handle, repository);
        service
    }

    pub fn new_with_channel_discovery_event_source(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
    ) -> (Self, HostDiscoveryEventSender) {
        let (source, sender) = create_host_discovery_event_bus();
        let service =
            Self::new_with_discovery_event_source(app_handle, repository, Box::new(source));
        (service, sender)
    }

    pub fn new_with_discovery_event_source(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        discovery_event_source: Box<dyn HostDiscoveryEventSource>,
    ) -> Self {
        Self {
            app_handle,
            repository,
            discovery_event_source: Arc::new(Mutex::new(discovery_event_source)),
            discovery_pump_started: AtomicBool::new(false),
        }
    }

    pub fn create_repository(app_handle: &AppHandle) -> Arc<dyn app_hosts::HostRepository> {
        let path = app_handle
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("hosts.json");

        match app_hosts::JsonFileHostRepository::load_or_seed(&path) {
            Ok(repo) => Arc::new(repo),
            Err(error) => {
                log::warn!(
                    "failed to initialize json host repository at {:?}: {}. falling back to in-memory repository",
                    path,
                    error
                );
                Arc::new(app_hosts::InMemoryHostRepository::seeded())
            }
        }
    }

    fn emit_hosts_updated(&self) {
        if let Err(error) = self.app_handle.emit(
            crate::shell::events::HOSTS_UPDATED,
            self.repository.list_hosts(),
        ) {
            log::warn!("failed to emit hostsUpdated: {}", error);
        }
    }

    fn emit_discovery_status_changed(&self) {
        if let Err(error) = self.app_handle.emit(
            crate::shell::events::DISCOVERY_STATUS_CHANGED,
            self.repository.get_discovery_status(),
        ) {
            log::warn!("failed to emit discoveryStatusChanged: {}", error);
        }
    }

    fn map_repo_error(error: app_hosts::HostRepoError) -> crate::error::AppError {
        match error {
            app_hosts::HostRepoError::NotFound(host_id) => {
                crate::error::AppError::NotFound(host_id)
            }
            app_hosts::HostRepoError::InvalidDraft(message) => {
                crate::error::AppError::InvalidParams(message)
            }
            app_hosts::HostRepoError::Unavailable => {
                crate::error::AppError::Internal("host repository unavailable".to_string())
            }
        }
    }

    pub fn ingest_discovery_event(&self, event: HostDiscoveryEvent) -> crate::error::AppResult<()> {
        if !self.repository.get_discovery_status().running {
            return Ok(());
        }
        match event {
            HostDiscoveryEvent::Snapshot { hosts, scanned_at } => {
                self.ingest_discovery_snapshot(hosts, scanned_at)?;
            }
        }
        Ok(())
    }

    pub fn pump_discovery_events_once(&self) -> crate::error::AppResult<usize> {
        let mut source = self.discovery_event_source.lock().map_err(|_| {
            crate::error::AppError::Internal("host discovery event source unavailable".to_string())
        })?;
        pump_host_discovery_events_from_source(source.as_mut(), |event| {
            self.ingest_discovery_event(event)
        })
    }

    pub fn spawn_discovery_event_pump(self: &Arc<Self>, interval: Duration) {
        if self.discovery_pump_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = Arc::clone(self);
        std::thread::spawn(move || loop {
            if let Err(error) = service.pump_discovery_events_once() {
                log::warn!("host discovery event pump failed: {}", error);
            }
            std::thread::sleep(interval);
        });
    }
}

#[async_trait]
impl HostsProvider for HostsService {
    fn list_hosts(&self) -> Vec<app_core::HostSummary> {
        self.repository.list_hosts()
    }

    fn get_host_by_id(&self, host_id: &str) -> crate::error::AppResult<app_core::HostDetail> {
        self.repository
            .get_host_by_id(host_id)
            .map_err(Self::map_repo_error)
    }

    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        let detail = self
            .repository
            .upsert_manual_host(draft)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        Ok(detail)
    }

    fn ingest_discovery_snapshot(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    ) -> crate::error::AppResult<Vec<app_core::HostSummary>> {
        let summaries = self
            .repository
            .upsert_discovered_hosts(hosts)
            .map_err(Self::map_repo_error)?;

        let mut status = self.repository.get_discovery_status();
        status.last_scan_at = Some(scanned_at.unwrap_or_else(|| Utc::now().to_rfc3339()));
        self.repository
            .update_discovery_status(status)
            .map_err(Self::map_repo_error)?;

        self.emit_hosts_updated();
        self.emit_discovery_status_changed();
        Ok(summaries)
    }

    fn delete_host(&self, host_id: &str) -> crate::error::AppResult<()> {
        self.repository
            .delete_host(host_id)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        Ok(())
    }

    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> crate::error::AppResult<app_core::HostDiscoveryStatus> {
        self.repository
            .update_discovery_status(status.clone())
            .map_err(Self::map_repo_error)?;
        self.emit_discovery_status_changed();
        Ok(self.repository.get_discovery_status())
    }

    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        self.repository.get_discovery_status()
    }
}
