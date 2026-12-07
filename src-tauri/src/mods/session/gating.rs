use crate::mods::session::TransportControlEvent;

pub(crate) fn should_accept_transport_event(
    snapshot: &app_core::SessionSnapshot,
    event: &TransportControlEvent,
) -> bool {
    let event_host_id = event_host_id(event);
    if event_host_id.trim().is_empty() {
        return false;
    }
    let Some(active_host_id) = snapshot.active_host_id.as_deref() else {
        return false;
    };
    if event_host_id != active_host_id {
        return false;
    }
    match event {
        TransportControlEvent::LoginPinRequested { .. }
        | TransportControlEvent::Authenticated { .. } => {
            matches!(snapshot.phase, app_core::SessionPhase::Authenticating)
        }
        TransportControlEvent::TransportInterrupted { .. } => matches!(
            snapshot.phase,
            app_core::SessionPhase::Authenticating | app_core::SessionPhase::Streaming
        ),
        TransportControlEvent::TransportRestored { .. } => {
            matches!(snapshot.phase, app_core::SessionPhase::Error) && snapshot.recovery.interrupted
        }
        TransportControlEvent::Disconnected { .. } => matches!(
            snapshot.phase,
            app_core::SessionPhase::Authenticating
                | app_core::SessionPhase::Streaming
                | app_core::SessionPhase::Error
        ),
    }
}

fn event_host_id(event: &TransportControlEvent) -> &str {
    match event {
        TransportControlEvent::LoginPinRequested { host_id, .. }
        | TransportControlEvent::Authenticated { host_id }
        | TransportControlEvent::TransportInterrupted { host_id, .. }
        | TransportControlEvent::TransportRestored { host_id }
        | TransportControlEvent::Disconnected { host_id, .. } => host_id.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::should_accept_transport_event;
    use crate::mods::session::TransportControlEvent;

    fn snapshot(
        phase: app_core::SessionPhase,
        active_host_id: Option<&str>,
        interrupted: bool,
    ) -> app_core::SessionSnapshot {
        app_core::SessionSnapshot {
            control_ready: false,
            phase,
            active_host_id: active_host_id.map(str::to_string),
            pending_host_id: None,
            registration_host_id: None,
            registration: app_core::RegistrationSnapshot {
                phase: app_core::RegistrationPhase::Idle,
                host_id: None,
                updated_at: "2026-03-28T00:00:00Z".to_string(),
                message: None,
            },
            recovery: app_core::SessionRecoverySnapshot {
                interrupted,
                resume_attempt: 0,
                resume_attempt_limit: 3,
                interruption_reason: None,
            },
            updated_at: "2026-03-28T00:00:00Z".to_string(),
            message: None,
        }
    }

    #[test]
    fn should_accept_transport_event_authenticating_login_pin_requested() {
        let snapshot = snapshot(
            app_core::SessionPhase::Authenticating,
            Some("host-a"),
            false,
        );
        let event = TransportControlEvent::LoginPinRequested {
            host_id: "host-a".to_string(),
            pin_incorrect: false,
        };
        assert!(should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_streaming_authenticated() {
        let snapshot = snapshot(app_core::SessionPhase::Streaming, Some("host-a"), false);
        let event = TransportControlEvent::Authenticated {
            host_id: "host-a".to_string(),
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_accept_transport_event_error_interrupted_transport_restored() {
        let snapshot = snapshot(app_core::SessionPhase::Error, Some("host-a"), true);
        let event = TransportControlEvent::TransportRestored {
            host_id: "host-a".to_string(),
        };
        assert!(should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_error_not_interrupted_transport_restored() {
        let snapshot = snapshot(app_core::SessionPhase::Error, Some("host-a"), false);
        let event = TransportControlEvent::TransportRestored {
            host_id: "host-a".to_string(),
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_idle_disconnected() {
        let snapshot = snapshot(app_core::SessionPhase::Idle, Some("host-a"), false);
        let event = TransportControlEvent::Disconnected {
            host_id: "host-a".to_string(),
            reason: None,
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_without_active_host_id() {
        let snapshot = snapshot(app_core::SessionPhase::Authenticating, None, false);
        let event = TransportControlEvent::LoginPinRequested {
            host_id: "host-a".to_string(),
            pin_incorrect: false,
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_when_host_id_mismatch() {
        let snapshot = snapshot(
            app_core::SessionPhase::Authenticating,
            Some("host-a"),
            false,
        );
        let event = TransportControlEvent::LoginPinRequested {
            host_id: "host-b".to_string(),
            pin_incorrect: false,
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_reject_transport_event_when_host_id_empty() {
        let snapshot = snapshot(
            app_core::SessionPhase::Authenticating,
            Some("host-a"),
            false,
        );
        let event = TransportControlEvent::LoginPinRequested {
            host_id: " ".to_string(),
            pin_incorrect: false,
        };
        assert!(!should_accept_transport_event(&snapshot, &event));
    }

    #[test]
    fn should_accept_transport_event_when_host_id_matches_and_semantics_match() {
        let snapshot = snapshot(app_core::SessionPhase::Error, Some("host-a"), true);
        let event = TransportControlEvent::TransportRestored {
            host_id: "host-a".to_string(),
        };
        assert!(should_accept_transport_event(&snapshot, &event));
    }
}
