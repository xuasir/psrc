pub mod bridge;
pub(crate) mod pump;
pub mod rpc;
pub mod service;

pub use service::HostsService;

use async_trait::async_trait;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum HostDiscoveryEvent {
    Snapshot {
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
    sender: Sender<HostDiscoveryEvent>,
}

impl HostDiscoveryEventSender {
    pub fn send(&self, event: HostDiscoveryEvent) -> crate::error::AppResult<()> {
        self.sender.send(event).map_err(|error| {
            crate::error::AppError::Internal(format!("host discovery event send failed: {error}"))
        })
    }
}

pub fn create_host_discovery_event_bus(
) -> (ChannelHostDiscoveryEventSource, HostDiscoveryEventSender) {
    let (sender, receiver) = mpsc::channel();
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
    fn list_hosts(&self) -> Vec<app_core::HostSummary>;
    fn get_host_by_id(&self, host_id: &str) -> crate::error::AppResult<app_core::HostDetail>;
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> crate::error::AppResult<app_core::HostDetail>;
    fn ingest_discovery_snapshot(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: Option<String>,
    ) -> crate::error::AppResult<Vec<app_core::HostSummary>>;
    fn delete_host(&self, host_id: &str) -> crate::error::AppResult<()>;
    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> crate::error::AppResult<app_core::HostDiscoveryStatus>;
    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus;
}

pub type HostsProviderRef = Arc<dyn HostsProvider>;
pub type HostDiscoveryEventSenderRef = Arc<HostDiscoveryEventSender>;
