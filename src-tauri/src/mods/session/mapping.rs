use crate::mods::session::TransportControlEvent;

pub(crate) fn map_event_to_signal(event: TransportControlEvent) -> psengine_ctrl::ControlSignal {
    match event {
        TransportControlEvent::LoginPinRequested { pin_incorrect, .. } => {
            psengine_ctrl::ControlSignal::LoginPinRequested { pin_incorrect }
        }
        TransportControlEvent::Authenticated { .. } => psengine_ctrl::ControlSignal::Authenticated,
        TransportControlEvent::TransportInterrupted { reason, .. } => {
            psengine_ctrl::ControlSignal::TransportInterrupted { reason }
        }
        TransportControlEvent::TransportRestored { .. } => {
            psengine_ctrl::ControlSignal::TransportRestored
        }
        TransportControlEvent::Disconnected { reason, .. } => {
            psengine_ctrl::ControlSignal::Disconnected { reason }
        }
    }
}

pub(crate) fn map_signal_to_event(
    signal: psengine_ctrl::ControlSignal,
    host_id: String,
) -> TransportControlEvent {
    match signal {
        psengine_ctrl::ControlSignal::LoginPinRequested { pin_incorrect } => {
            TransportControlEvent::LoginPinRequested {
                host_id: host_id.clone(),
                pin_incorrect,
            }
        }
        psengine_ctrl::ControlSignal::Authenticated => TransportControlEvent::Authenticated {
            host_id: host_id.clone(),
        },
        psengine_ctrl::ControlSignal::TransportInterrupted { reason } => {
            TransportControlEvent::TransportInterrupted {
                host_id: host_id.clone(),
                reason,
            }
        }
        psengine_ctrl::ControlSignal::TransportRestored => {
            TransportControlEvent::TransportRestored {
                host_id: host_id.clone(),
            }
        }
        psengine_ctrl::ControlSignal::Disconnected { reason } => {
            TransportControlEvent::Disconnected { host_id, reason }
        }
    }
}
