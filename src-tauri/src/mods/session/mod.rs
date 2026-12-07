#[cfg(test)]
pub mod bridge;
mod control;
mod creation_store;
pub(crate) mod credentials;
pub(crate) mod gating;
pub(crate) mod mapping;
pub mod player;
pub(crate) mod pump;
pub(crate) mod registration_transport;
pub mod remote_pairing;
pub mod rpc;
pub mod service;

pub use service::SessionService;

use async_trait::async_trait;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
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
    sender: SyncSender<TransportControlEvent>,
}

impl SessionTransportEventSender {
    pub fn send(&self, event: TransportControlEvent) -> crate::error::AppResult<()> {
        self.sender.try_send(event).map_err(|error| {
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
    let (sender, receiver) = mpsc::sync_channel(256);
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
    fn remote_pairing_snapshot(&self) -> Option<remote_pairing::RemotePairingSnapshot> {
        None
    }
    fn remote_pairing_active(&self) -> bool {
        false
    }
    fn cancel_remote_pairing(&self) {}
    async fn pair_remote(
        &self,
        _host_id: String,
        _device_id: String,
        _client: Arc<psengine_remote::signaling::PsnClient>,
    ) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal("远程配对不可用".into()))
    }
    fn configure_psn(
        &self,
        _client: Arc<psengine_remote::signaling::PsnClient>,
    ) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal(
            "PSN 宿主装配不可用".into(),
        ))
    }
    fn clear_psn(&self) -> crate::error::AppResult<()> {
        Ok(())
    }
    async fn clear_psn_after_cleanup(&self) -> crate::error::AppResult<()> {
        self.clear_psn()
    }
    fn playback_snapshot(&self) -> player::PlaybackSnapshot {
        player::PlaybackSnapshot::default()
    }
    fn focus_player(&self) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal("串流播放器待装配".into()))
    }
    async fn start_streaming(
        &self,
        _host_id: String,
        _config: Option<player::PlayerConfig>,
        _route: player::ConnectionRoute,
        _device_id: Option<String>,
    ) -> crate::error::AppResult<player::PlaybackSnapshot> {
        Err(crate::error::AppError::Internal("原生播放器待装配".into()))
    }
    async fn configure_player(
        &self,
        _generation: u64,
        _config: player::PlayerConfig,
    ) -> crate::error::AppResult<player::PlaybackSnapshot> {
        Err(crate::error::AppError::Internal("原生播放器待装配".into()))
    }
    async fn player_action(
        &self,
        _generation: u64,
        _action: player::PlayerAction,
    ) -> crate::error::AppResult<player::PlaybackSnapshot> {
        Err(crate::error::AppError::Internal("原生播放器待装配".into()))
    }
    fn get_snapshot(&self) -> app_core::SessionSnapshot;
    fn select_host(
        &self,
        host_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn start_registration(
        &self,
        host_id: String,
        input: psengine_registry::HostPreparationInput,
    ) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn prepare_registration(
        &self,
        host_id: String,
        input: psengine_registry::HostPreparationInput,
    ) -> crate::error::AppResult<psengine_registry::HostPreparation>;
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
    fn configure_remote(
        &self,
        _client: Arc<psengine_remote::signaling::PsnClient>,
        _config: app_session::remote::RemoteNetworkConfig,
    ) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal("远程连接器待装配".into()))
    }
    fn connect_remote(
        &self,
        _host_id: String,
        _device_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        Err(crate::error::AppError::Internal("远程连接器待装配".into()))
    }
    fn disconnect(&self) -> crate::error::AppResult<app_core::SessionActionResult>;
    fn request_player_stop(&self) {}
    fn request_player_stop_with_sleep(&self) {
        self.request_player_stop();
    }
    fn request_registration_cancel(&self);
    fn shutdown_control(&self);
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

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn session_channel_has_bounded_capacity() {
        let (mut source, sender) = create_session_transport_event_bus();
        let event = TransportControlEvent::Authenticated {
            host_id: "host".to_string(),
        };
        for _ in 0..256 {
            sender.send(event.clone()).unwrap();
        }
        assert!(sender.send(event.clone()).is_err());
        source.poll_event().unwrap();
        sender.send(event).unwrap();
    }
}
