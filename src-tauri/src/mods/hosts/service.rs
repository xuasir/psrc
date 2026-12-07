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
use tauri::{AppHandle, Manager};

pub struct HostsService {
    discovery_error: Mutex<Option<String>>,
    app_handle: AppHandle,
    repository: Arc<dyn app_hosts::HostRepository>,
    discovery_event_source: Arc<Mutex<Box<dyn HostDiscoveryEventSource>>>,
    discovery_pump_started: AtomicBool,
    discovery_runtime: Mutex<DiscoveryRuntime>,
}

struct DiscoveryRuntime {
    bridge: Result<super::bridge::PollingHostDiscoveryBridge, String>,
    sender: Option<HostDiscoveryEventSender>,
    task: Option<app_core::BackgroundTask>,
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
        let mut service =
            Self::new_with_discovery_event_source(app_handle, repository, Box::new(source));
        let runtime = service
            .discovery_runtime
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        runtime.sender = Some(sender.clone());
        if super::bridge::ConfiguredHostDiscoveryBridge::from_env().enabled {
            if let Err(error) = service.update_discovery_status(app_core::HostDiscoveryStatus {
                running: true,
                last_scan_at: None,
                generation: 0,
            }) {
                log::warn!("initial discovery start failed: {}", error);
            }
        }
        (service, sender)
    }

    pub fn new_with_discovery_event_source(
        app_handle: AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        discovery_event_source: Box<dyn HostDiscoveryEventSource>,
    ) -> Self {
        Self {
            app_handle,
            discovery_error: Mutex::new(None),
            repository,
            discovery_event_source: Arc::new(Mutex::new(discovery_event_source)),
            discovery_pump_started: AtomicBool::new(false),
            discovery_runtime: Mutex::new(DiscoveryRuntime {
                bridge: super::bridge::ConfiguredHostDiscoveryBridge::from_env()
                    .polling_bridge()
                    .map(|mut bridge| {
                        bridge.enabled = true;
                        bridge
                    })
                    .map_err(|e| e.to_string()),
                sender: None,
                task: None,
            }),
        }
    }

    pub fn create_repository(app_handle: &AppHandle) -> Arc<dyn app_hosts::HostRepository> {
        let path = app_handle
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("hosts.json");

        let storage = Arc::new(super::file_storage::FileHostStorage::new(path.clone()));
        match app_hosts::PersistentHostRepository::load_or_empty(storage) {
            Ok(repo) => Arc::new(repo),
            Err(error) => {
                log::warn!(
                    "failed to initialize json host repository at {:?}: {}. falling back to in-memory repository",
                    path,
                    error
                );
                Arc::new(app_hosts::InMemoryHostRepository::empty())
            }
        }
    }

    fn emit_hosts_updated(&self) {
        if let Err(error) = crate::shell::runtime_logs::event(
            &self.app_handle,
            crate::shell::events::HOSTS_UPDATED,
            self.repository.list_hosts(),
        ) {
            log::warn!("failed to emit hostsUpdated: {}", error);
        }
    }

    fn emit_discovery_status_changed(&self) {
        if let Err(error) = crate::shell::runtime_logs::event(
            &self.app_handle,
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
        match event {
            HostDiscoveryEvent::Failed {
                generation,
                message,
            } => {
                let status = self.get_discovery_status();
                if status.running && status.generation == generation {
                    *self
                        .discovery_error
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(message.clone());
                    use tauri::Emitter;
                    let _ = self.app_handle.emit("discoveryFailure", Some(message));
                }
            }
            HostDiscoveryEvent::Snapshot {
                generation,
                hosts,
                scanned_at,
            } => {
                self.ingest_discovery_snapshot(generation, hosts, scanned_at)?;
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

    pub fn spawn_discovery_event_pump(
        self: &Arc<Self>,
        interval: Duration,
    ) -> Option<app_core::BackgroundTask> {
        if self.discovery_pump_started.swap(true, Ordering::AcqRel) {
            return None;
        }
        let service = Arc::downgrade(self);
        Some(app_core::BackgroundTask::spawn(move |cancellation| {
            while !cancellation.is_cancelled() {
                let Some(service) = service.upgrade() else {
                    break;
                };
                if let Err(error) = service.pump_discovery_events_once() {
                    log::warn!("host discovery event pump failed: {}", error);
                }
                if cancellation.wait_cancelled(interval) {
                    break;
                }
            }
        }))
    }
}

#[async_trait]
impl HostsProvider for HostsService {
    fn library(&self) -> app_hosts::HostLibrary {
        self.repository.library()
    }
    fn stage_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        let detail = self
            .repository
            .stage_manual_host(draft)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        Ok(detail)
    }
    fn save_host(
        &self,
        host_id: &str,
        associate_with: Option<&str>,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        let detail = self
            .repository
            .save_host(host_id, associate_with)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        self.get_host_by_id(&detail.id)
    }
    fn discard_staged_host(&self, host_id: &str) -> crate::error::AppResult<()> {
        self.repository
            .discard_staged_host(host_id)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        Ok(())
    }
    fn discovery_error(&self) -> Option<String> {
        self.discovery_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .or_else(|| {
                self.discovery_runtime
                    .lock()
                    .ok()
                    .and_then(|runtime| runtime.bridge.as_ref().err().cloned())
            })
    }
    fn preferences(&self) -> std::collections::BTreeMap<String, app_hosts::HostPreferences> {
        self.repository.preferences()
    }
    fn update_preferences(
        &self,
        host_id: &str,
        preferences: app_hosts::HostPreferences,
    ) -> crate::error::AppResult<()> {
        self.repository
            .update_preferences(host_id, preferences)
            .map_err(Self::map_repo_error)?;
        self.emit_hosts_updated();
        Ok(())
    }
    fn list_hosts(&self) -> Vec<app_core::HostSummary> {
        self.repository.list_hosts()
    }

    fn get_host_by_id(&self, host_id: &str) -> crate::error::AppResult<app_core::HostDetail> {
        let mut host = self
            .repository
            .get_host_by_id(host_id)
            .map_err(Self::map_repo_error)?;
        host.registration_record = host
            .registration_record
            .as_ref()
            .map(app_core::HostRegistrationRecord::public_metadata);
        Ok(host)
    }

    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        let mut detail = self
            .repository
            .upsert_manual_host(draft)
            .map_err(Self::map_repo_error)?;
        detail.registration_record = detail
            .registration_record
            .as_ref()
            .map(app_core::HostRegistrationRecord::public_metadata);
        self.emit_hosts_updated();
        Ok(detail)
    }

    fn ingest_discovery_snapshot(
        &self,
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    ) -> crate::error::AppResult<Vec<app_core::HostSummary>> {
        let accepted = self
            .repository
            .apply_discovery_snapshot(
                generation,
                hosts,
                scanned_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
            )
            .map_err(Self::map_repo_error)?;
        if accepted {
            if self
                .discovery_error
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .is_some()
            {
                use tauri::Emitter;
                let _ = self
                    .app_handle
                    .emit::<Option<String>>("discoveryFailure", None);
            }
            self.emit_hosts_updated();
            self.emit_discovery_status_changed();
        }
        Ok(self.repository.list_hosts())
    }

    fn delete_host(&self, host_id: &str) -> crate::error::AppResult<()> {
        use app_session::RegistrationCredentialStore;
        let host = self
            .repository
            .get_host_by_id(host_id)
            .map_err(Self::map_repo_error)?;
        let reference = host
            .registration_record
            .as_ref()
            .and_then(|record| record.credential_ref.as_deref());
        let credentials = crate::mods::session::credentials::SystemRegistrationCredentialStore;
        let secret = reference
            .map(|reference| credentials.read(reference))
            .transpose()
            .map_err(|_| {
                crate::error::AppError::Internal("配对凭据读取失败，主机记录已保留".into())
            })?;
        let pin = super::pin::read(host_id)?;
        super::pin::remove(host_id)?;
        if let Some(reference) = reference {
            if credentials.remove(reference).is_err() {
                if let Some(pin) = &pin {
                    let _ = super::pin::write(host_id, pin);
                }
                return Err(crate::error::AppError::Internal(
                    "配对凭据清理失败，主机记录已保留".into(),
                ));
            }
        }
        // 文件提交失败补偿恢复凭据，使保留的主机继续可用。
        if let Err(error) = self.repository.delete_host(host_id) {
            if let (Some(reference), Some(secret)) = (reference, secret.as_ref()) {
                let _ = credentials.write(reference, secret);
            }
            if let Some(pin) = &pin {
                let _ = super::pin::write(host_id, pin);
            }
            return Err(Self::map_repo_error(error));
        }
        self.emit_hosts_updated();
        Ok(())
    }

    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> crate::error::AppResult<app_core::HostDiscoveryStatus> {
        let mut runtime = self.discovery_runtime.lock().map_err(|_| {
            crate::error::AppError::Internal("discovery runtime unavailable".into())
        })?;
        if status.running {
            runtime
                .bridge
                .as_ref()
                .map_err(|e| crate::error::AppError::InvalidParams(e.clone()))?;
            if runtime.sender.is_none() {
                return Err(crate::error::AppError::Internal(
                    "discovery delivery unavailable".into(),
                ));
            }
        }
        self.repository
            .update_discovery_status(status.clone())
            .map_err(Self::map_repo_error)?;
        let next = self.repository.get_discovery_status();
        // 先使旧代际失效，再取消并回收旧扫描；队列内的旧快照由仓储拒绝。
        drop(runtime.task.take());
        if next.running {
            runtime.task = runtime
                .bridge
                .as_ref()
                .unwrap()
                .start_generation(runtime.sender.as_ref().unwrap().clone(), next.generation);
        }
        drop(runtime);
        self.emit_discovery_status_changed();
        Ok(self.repository.get_discovery_status())
    }

    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        self.repository.get_discovery_status()
    }

    fn shutdown_discovery(&self) {
        if let Ok(mut runtime) = self.discovery_runtime.lock() {
            if let Some(task) = &runtime.task {
                task.request_stop();
            }
            drop(runtime.task.take());
        }
    }

    fn wake_host(&self, host_id: String) -> crate::error::AppResult<app_core::HostWakeupResult> {
        use std::net::ToSocketAddrs;
        let host = self
            .repository
            .get_host_by_id(&host_id)
            .map_err(Self::map_repo_error)?;
        let protocol = match host.platform {
            app_core::HostPlatform::Ps4 => psengine_discovery::DiscoveryProtocol::Ps4,
            app_core::HostPlatform::Ps5 => psengine_discovery::DiscoveryProtocol::Ps5,
            _ => {
                return Err(crate::error::AppError::InvalidParams(
                    "唤醒需要明确的主机平台".into(),
                ))
            }
        };
        let record = host.registration_record.as_ref().ok_or_else(|| {
            crate::error::AppError::InvalidParams("唤醒需要已保存的配对凭据".into())
        })?;
        use app_session::RegistrationRecordSink;
        let sink = app_session::CredentialBackedRegistrationSink::new(
            self.repository.clone(),
            Arc::new(crate::mods::session::credentials::SystemRegistrationCredentialStore),
        );
        let record = sink
            .resolve_registration_record(record)
            .map_err(|e| crate::error::AppError::Internal(e.to_string()))?;
        let credential =
            psengine_discovery::WakeupCredential::from_registration_key(&record.rp_regist_key)
                .map_err(|e| crate::error::AppError::InvalidParams(e.to_string()))?;
        let address = app_core::HostAddress::parse(host.address.as_deref().unwrap_or(""))
            .map_err(|e| crate::error::AppError::InvalidParams(e.to_string()))?;
        let destination = (address.as_str(), protocol.port())
            .to_socket_addrs()
            .map_err(|e| crate::error::AppError::Internal(format!("唤醒地址解析失败：{e}")))?
            .next()
            .ok_or_else(|| crate::error::AppError::Internal("唤醒地址缺少目标".into()))?;
        psengine_discovery::send_wakeup(&psengine_discovery::WakeupRequest {
            target: psengine_discovery::DiscoveryTarget::new(destination, protocol),
            credential,
        })
        .map_err(|e| crate::error::AppError::Internal(e.to_string()))?;
        let status = self
            .update_discovery_status(app_core::HostDiscoveryStatus {
                running: true,
                last_scan_at: None,
                generation: 0,
            })
            .unwrap_or_else(|error| {
                log::warn!("唤醒已发送，广播发现启动失败：{error}");
                self.get_discovery_status()
            });
        Ok(app_core::HostWakeupResult {
            host_id,
            submitted: true,
            discovery_generation: status.generation,
            awaiting_discovery: true,
        })
    }

    fn probe_ready(&self, host_id: String) -> crate::error::AppResult<bool> {
        let host = self
            .repository
            .get_host_by_id(&host_id)
            .map_err(Self::map_repo_error)?;
        super::readiness::probe(&host)
    }
}
