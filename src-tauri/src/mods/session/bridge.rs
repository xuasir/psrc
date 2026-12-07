use crate::mods::session::{
    SessionProviderRef, SessionTransportEventSender, TransportControlEvent,
};
use std::time::Duration;

pub trait SessionTransportBridge: Send + Sync {
    fn start(
        &self,
        session_provider: SessionProviderRef,
        sender: SessionTransportEventSender,
    ) -> Option<app_core::BackgroundTask>;
}

#[derive(Debug, Clone, Copy)]
pub struct StubSessionTransportBridge {
    pub enabled: bool,
    pub interval: Duration,
}

impl StubSessionTransportBridge {
    pub fn from_env() -> Self {
        let enabled = matches!(
            std::env::var("PSRC_STUB_TRANSPORT_BRIDGE").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "on" | "ON")
        );
        Self {
            enabled,
            interval: Duration::from_secs(2),
        }
    }

    fn tick_once_with_snapshot(
        enabled: bool,
        snapshot: app_core::SessionSnapshot,
        sender: &SessionTransportEventSender,
        last_sent_interrupted_host: &mut Option<String>,
    ) -> crate::error::AppResult<bool> {
        if !enabled {
            return Ok(false);
        }
        if !snapshot.recovery.interrupted {
            *last_sent_interrupted_host = None;
            return Ok(false);
        }
        let Some(host_id) = snapshot.active_host_id else {
            *last_sent_interrupted_host = None;
            return Ok(false);
        };
        if last_sent_interrupted_host.as_deref() == Some(host_id.as_str()) {
            return Ok(false);
        }
        sender.send(TransportControlEvent::TransportRestored {
            host_id: host_id.clone(),
        })?;
        *last_sent_interrupted_host = Some(host_id);
        Ok(true)
    }
}

impl SessionTransportBridge for StubSessionTransportBridge {
    fn start(
        &self,
        session_provider: SessionProviderRef,
        sender: SessionTransportEventSender,
    ) -> Option<app_core::BackgroundTask> {
        if !self.enabled {
            return None;
        }
        let interval = self.interval;
        let mut last_sent_interrupted_host: Option<String> = None;
        Some(app_core::BackgroundTask::spawn(move |cancellation| {
            while !cancellation.is_cancelled() {
                let snapshot = session_provider.get_snapshot();
                if let Err(error) = Self::tick_once_with_snapshot(
                    true,
                    snapshot,
                    &sender,
                    &mut last_sent_interrupted_host,
                ) {
                    log::warn!("stub session transport bridge tick failed: {}", error);
                }
                if cancellation.wait_cancelled(interval) {
                    break;
                }
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::StubSessionTransportBridge;
    use crate::mods::session::{create_session_transport_event_bus, SessionTransportEventSource};

    fn snapshot(active_host_id: Option<&str>, interrupted: bool) -> app_core::SessionSnapshot {
        app_core::SessionSnapshot {
            control_ready: false,
            phase: app_core::SessionPhase::Error,
            active_host_id: active_host_id.map(str::to_string),
            pending_host_id: None,
            registration_host_id: None,
            registration: app_core::RegistrationSnapshot {
                phase: app_core::RegistrationPhase::Idle,
                host_id: None,
                updated_at: "2026-03-30T00:00:00Z".to_string(),
                message: None,
            },
            recovery: app_core::SessionRecoverySnapshot {
                interrupted,
                resume_attempt: 0,
                resume_attempt_limit: 3,
                interruption_reason: None,
            },
            updated_at: "2026-03-30T00:00:00Z".to_string(),
            message: None,
        }
    }

    #[test]
    fn tick_once_should_not_send_when_disabled() {
        let (mut source, sender) = create_session_transport_event_bus();
        let mut last_sent_interrupted_host = None;
        let sent = StubSessionTransportBridge::tick_once_with_snapshot(
            false,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("tick should succeed");
        assert!(!sent);
        let event = source.poll_event().expect("poll should succeed");
        assert!(event.is_none());
    }

    #[test]
    fn tick_once_should_send_when_enabled_and_interrupted_host_present() {
        let (mut source, sender) = create_session_transport_event_bus();
        let mut last_sent_interrupted_host = None;
        let sent = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("tick should succeed");
        assert!(sent);
        let event = source.poll_event().expect("poll should succeed");
        assert!(matches!(
            event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-a"
        ));
    }

    #[test]
    fn tick_once_should_deduplicate_continuous_interrupted_for_same_host() {
        let (mut source, sender) = create_session_transport_event_bus();
        let mut last_sent_interrupted_host = None;
        let first = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("first tick should succeed");
        let second = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("second tick should succeed");
        assert!(first);
        assert!(!second);
        let first_event = source.poll_event().expect("poll should succeed");
        let second_event = source.poll_event().expect("poll should succeed");
        assert!(matches!(
            first_event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-a"
        ));
        assert!(second_event.is_none());
    }

    #[test]
    fn tick_once_should_send_again_after_interrupted_cleared() {
        let (mut source, sender) = create_session_transport_event_bus();
        let mut last_sent_interrupted_host = None;
        let first = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("first tick should succeed");
        let reset = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), false),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("reset tick should succeed");
        let second = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("second interrupted tick should succeed");
        assert!(first);
        assert!(!reset);
        assert!(second);

        let first_event = source.poll_event().expect("poll should succeed");
        let second_event = source.poll_event().expect("poll should succeed");
        let third_event = source.poll_event().expect("poll should succeed");
        assert!(matches!(
            first_event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-a"
        ));
        assert!(matches!(
            second_event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-a"
        ));
        assert!(third_event.is_none());
    }

    #[test]
    fn tick_once_should_send_for_new_host_when_active_host_switched() {
        let (mut source, sender) = create_session_transport_event_bus();
        let mut last_sent_interrupted_host = None;
        let first = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-a"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("first tick should succeed");
        let second = StubSessionTransportBridge::tick_once_with_snapshot(
            true,
            snapshot(Some("host-b"), true),
            &sender,
            &mut last_sent_interrupted_host,
        )
        .expect("second tick should succeed");
        assert!(first);
        assert!(second);

        let first_event = source.poll_event().expect("poll should succeed");
        let second_event = source.poll_event().expect("poll should succeed");
        let third_event = source.poll_event().expect("poll should succeed");
        assert!(matches!(
            first_event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-a"
        ));
        assert!(matches!(
            second_event,
            Some(crate::mods::session::TransportControlEvent::TransportRestored { host_id })
                if host_id == "host-b"
        ));
        assert!(third_event.is_none());
    }
}
