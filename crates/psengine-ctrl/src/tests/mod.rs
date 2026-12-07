use std::sync::{Arc, Mutex};

mod capacity;

use super::{
    build_session_request, evaluate_session_response,
    parse_session_response_envelope_from_header_text, ControlChannelHandshakeOutcome,
    ControlChannelHandshakeRequest, ControlChannelTransport, ControlProtocolError,
    ControlSessionCommand, ControlSessionEngine, ControlSessionExecutionResult, ControlSessionMode,
    ControlSessionStartRequest, ControlSignal, ControlSignalSource, QueueControlSignalSource,
    SessionRequestBuildInput, SessionRequestResult, SessionRequestTransport,
    SessionRequestTransportRequest, StatefulControlSessionEngine,
};

fn request() -> ControlSessionStartRequest {
    ControlSessionStartRequest {
        launch_request: app_core::SessionLaunchRequest {
            target: None,
            host_id: "ps5-living-room".to_string(),
            host_address: "192.168.50.28".to_string(),
            platform: app_core::HostPlatform::Ps4,
            credentials: app_core::SessionCredentialMaterial {
                rp_regist_key: "00112233445566778899aabbccddeeff".to_string(),
                rp_key: "445566778899aabbccddeeff00112233".to_string(),
                rp_key_type: 5,
                server_mac: "aabbccddeeff".to_string(),
            },
            server_nickname: Some("Living Room PS5".to_string()),
            ap_ssid: None,
            ap_bssid: None,
            ap_key: None,
            ap_name: None,
            created_at: "2026-03-27T12:00:00Z".to_string(),
        },
        host_name: "Living Room PS5".to_string(),
    }
}

struct RecordingFakeTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    response: String,
}

impl SessionRequestTransport for RecordingFakeTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut guard = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        guard.push(request.clone());
        Ok(self.response.clone())
    }
}

struct SequencedFakeTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    responses: Arc<Mutex<Vec<String>>>,
}

impl SessionRequestTransport for SequencedFakeTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut responses = self
            .responses
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        if responses.is_empty() {
            return Err(super::ControlProtocolError::Unavailable);
        }
        Ok(responses.remove(0))
    }
}

struct SequencedResultTransport {
    observed: Arc<Mutex<Vec<SessionRequestTransportRequest>>>,
    responses: Arc<Mutex<Vec<Result<String, ControlProtocolError>>>>,
}

impl SessionRequestTransport for SequencedResultTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, super::ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut responses = self
            .responses
            .lock()
            .map_err(|_| super::ControlProtocolError::Unavailable)?;
        if responses.is_empty() {
            return Err(super::ControlProtocolError::Unavailable);
        }
        responses.remove(0)
    }
}

struct SequencedControlTransport {
    observed: Arc<Mutex<Vec<ControlChannelHandshakeRequest>>>,
    outcomes: Arc<Mutex<Vec<Result<ControlChannelHandshakeOutcome, ControlProtocolError>>>>,
}

impl ControlChannelTransport for SequencedControlTransport {
    fn handshake(
        &self,
        request: &ControlChannelHandshakeRequest,
    ) -> Result<ControlChannelHandshakeOutcome, ControlProtocolError> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        observed.push(request.clone());
        drop(observed);

        let mut outcomes = self
            .outcomes
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        if outcomes.is_empty() {
            return Err(ControlProtocolError::Unavailable);
        }
        outcomes.remove(0)
    }
}

struct SequencedControlSignalSource {
    signals: Arc<Mutex<Vec<Option<ControlSignal>>>>,
    polls: Arc<Mutex<u32>>,
}

impl ControlSignalSource for SequencedControlSignalSource {
    fn poll_signal(&mut self) -> Result<Option<ControlSignal>, ControlProtocolError> {
        let mut polls = self
            .polls
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        *polls = polls.saturating_add(1);
        drop(polls);

        let mut guard = self
            .signals
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        if guard.is_empty() {
            return Ok(None);
        }
        Ok(guard.remove(0))
    }
}

mod handshake;
mod recovery;
mod request;
mod signals;
