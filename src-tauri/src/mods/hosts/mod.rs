pub mod bridge;
mod discovery_config;
mod file_storage;
pub(crate) mod pin;
pub(crate) mod pump;
mod readiness;
pub mod rpc;
pub mod service;

pub use service::HostsService;

use async_trait::async_trait;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum HostDiscoveryEvent {
    Failed {
        generation: u64,
        message: String,
    },
    Snapshot {
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    },
}

pub trait HostDiscoveryEventSource: Send {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<HostDiscoveryEvent>>;
}

pub struct NoopHostDiscoveryEventSource;

impl HostDiscoveryEventSource for NoopHostDiscoveryEventSource {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<HostDiscoveryEvent>> {
        Ok(None)
    }
}

pub struct ChannelHostDiscoveryEventSource {
    receiver: Receiver<HostDiscoveryEvent>,
}

#[derive(Clone)]
pub struct HostDiscoveryEventSender {
    sender: SyncSender<HostDiscoveryEvent>,
}

impl HostDiscoveryEventSender {
    pub fn send(&self, event: HostDiscoveryEvent) -> crate::error::AppResult<()> {
        self.sender.try_send(event).map_err(|error| {
            crate::error::AppError::Internal(format!("host discovery event send failed: {error}"))
        })
    }
}

pub fn create_host_discovery_event_bus(
) -> (ChannelHostDiscoveryEventSource, HostDiscoveryEventSender) {
    let (sender, receiver) = mpsc::sync_channel(256);
    (
        ChannelHostDiscoveryEventSource { receiver },
        HostDiscoveryEventSender { sender },
    )
}

impl HostDiscoveryEventSource for ChannelHostDiscoveryEventSource {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<HostDiscoveryEvent>> {
        match self.receiver.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(crate::error::AppError::Internal(
                "host discovery event channel disconnected".to_string(),
            )),
        }
    }
}

#[async_trait]
pub trait HostsProvider: Send + Sync {
    fn library(&self) -> app_hosts::HostLibrary {
        app_hosts::HostLibrary::group(self.list_hosts(), &self.preferences())
    }
    fn stage_manual_host(
        &self,
        _draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        Err(crate::error::AppError::Internal(
            "主机草稿保存不可用".into(),
        ))
    }
    fn save_host(
        &self,
        _host_id: &str,
        _associate_with: Option<&str>,
    ) -> crate::error::AppResult<app_core::HostDetail> {
        Err(crate::error::AppError::Internal("主机保存不可用".into()))
    }
    fn discard_staged_host(&self, _host_id: &str) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal(
            "主机草稿清理不可用".into(),
        ))
    }
    fn discovery_error(&self) -> Option<String> {
        None
    }
    fn preferences(&self) -> std::collections::BTreeMap<String, app_hosts::HostPreferences> {
        Default::default()
    }
    fn update_preferences(
        &self,
        _host_id: &str,
        _preferences: app_hosts::HostPreferences,
    ) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal(
            "主机偏好保存不可用".into(),
        ))
    }
    fn list_hosts(&self) -> Vec<app_core::HostSummary>;
    fn get_host_by_id(&self, host_id: &str) -> crate::error::AppResult<app_core::HostDetail>;
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail>;
    fn ingest_discovery_snapshot(
        &self,
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    ) -> crate::error::AppResult<Vec<app_core::HostSummary>>;
    fn delete_host(&self, host_id: &str) -> crate::error::AppResult<()>;
    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> crate::error::AppResult<app_core::HostDiscoveryStatus>;
    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus;
    fn shutdown_discovery(&self);
    fn wake_host(&self, host_id: String) -> crate::error::AppResult<app_core::HostWakeupResult>;
    fn probe_ready(&self, host_id: String) -> crate::error::AppResult<bool>;
}

pub type HostsProviderRef = Arc<dyn HostsProvider>;
pub type HostDiscoveryEventSenderRef = Arc<HostDiscoveryEventSender>;

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn discovery_channel_has_bounded_capacity() {
        let (mut source, sender) = create_host_discovery_event_bus();
        let event = HostDiscoveryEvent::Snapshot {
            generation: 0,
            hosts: vec![],
            scanned_at: None,
        };
        for _ in 0..256 {
            sender.send(event.clone()).unwrap();
        }
        assert!(sender.send(event.clone()).is_err());
        source.poll_event().unwrap();
        sender.send(event).unwrap();
    }
}
