pub mod bridge;
pub(crate) mod gating;
pub(crate) mod mapping;
pub(crate) mod pump;
pub(crate) mod registration_transport;
pub mod rpc;
pub mod service;

pub use service::SessionService;

use async_trait::async_trait;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum TransportControlEvent {
    LoginPinRequested {
        host_id: String,
        pin_incorrect: bool,
    },
    Authenticated {
        host_id: String,
    },
    TransportInterrupted {
        host_id: String,
        reason: String,
    },
    TransportRestored {
        host_id: String,
    },
    Disconnected {
        host_id: String,
        reason: Option<String>,
    },
}

pub trait SessionTransportEventSource: Send {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<TransportControlEvent>>;
}

pub struct NoopSessionTransportEventSource;

impl SessionTransportEventSource for NoopSessionTransportEventSource {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<TransportControlEvent>> {
        Ok(None)
    }
}

pub struct ChannelSessionTransportEventSource {
    receiver: Receiver<TransportControlEvent>,
}

#[derive(Clone)]
pub struct SessionTransportEventSender {
    sender: Sender<TransportControlEvent>,
}

impl SessionTransportEventSender {
    pub fn send(&self, event: TransportControlEvent) -> crate::error::AppResult<()> {
        self.sender.send(event).map_err(|error| {
            crate::error::AppError::Internal(format!(
                "session transport event send failed: {error}"
            ))
        })
    }
}

pub fn create_session_transport_event_bus() -> (
    ChannelSessionTransportEventSource,
    SessionTransportEventSender,
) {
    let (sender, receiver) = mpsc::channel();
    (
        ChannelSessionTransportEventSource { receiver },
        SessionTransportEventSender { sender },
    )
}

impl SessionTransportEventSource for ChannelSessionTransportEventSource {
    fn poll_event(&mut self) -> crate::error::AppResult<Option<TransportControlEvent>> {
        match self.receiver.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(crate::error::AppError::Internal(
                "session transport event channel disconnected".to_string(),
            )),
        }
    }
}

#[async_trait]
pub trait SessionProvider: Send + Sync {
    fn get_snapshot(&self) -> app_core::SessionSnapshot;
    fn select_host(
        &self,
        host_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn start_registration(
        &self,
        host_id: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn submit_registration_pin(
        &self,
        pin: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn submit_registration_credentials(
        &self,
        payload: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn finalize_registration(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn submit_control_login_pin(
        &self,
        pin: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn apply_control_signal(
        &self,
        signal_type: String,
        pin_incorrect: Option<bool>,
        reason: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn poll_control_signal(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn report_transport_interruption(
        &self,
        reason: String,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn resume_session(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn cancel_registration(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn connect(&self, host_id: String) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn disconnect(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
}

#[async_trait]
pub trait SessionTransportIngress: Send + Sync {
    fn ingest_transport_event(
        &self,
        event: TransportControlEvent,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
}

pub type SessionProviderRef = Arc<dyn SessionProvider>;
pub type SessionTransportIngressRef = Arc<dyn SessionTransportIngress>;
pub type SessionTransportEventSenderRef = Arc<SessionTransportEventSender>;
