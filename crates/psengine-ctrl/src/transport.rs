use crate::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CONTROL_SIGNAL_QUEUE_CAPACITY: usize = 256;

#[derive(Clone, PartialEq, Eq)]
pub struct SessionRequestTransportRequest {
    pub host: String,
    pub port: u16,
    pub request_header_text: String,
    pub expected_rp_version: String,
    pub mode: ControlSessionMode,
}

pub trait SessionRequestTransport: Send + Sync {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, ControlProtocolError>;
}

pub struct StubSessionRequestTransport;

impl SessionRequestTransport for StubSessionRequestTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, ControlProtocolError> {
        Ok(match request.mode {
            ControlSessionMode::VersionMismatchOnStart => {
                "HTTP/1.1 400 Bad Request\r\nRP-Version: 9.0\r\nRP-Application-Reason: 0x80108bff\r\n\r\n"
                    .to_string()
            }
            ControlSessionMode::InvalidNonceOnStart => format!(
                "HTTP/1.1 200 OK\r\nRP-Nonce: invalid-base64***\r\nRP-Version: {}\r\n\r\n",
                request.expected_rp_version
            ),
            ControlSessionMode::FailOnStart => {
                "HTTP/1.1 503 Service Unavailable\r\nRP-Application-Reason: 0x80108b00\r\n\r\n"
                    .to_string()
            }
            ControlSessionMode::RequireLoginPinOnStart | ControlSessionMode::ReadyOnStart => {
                format!(
                    "HTTP/1.1 200 OK\r\nRP-Nonce: AAECAwQFBgcICQoLDA0ODw==\r\nRP-Version: {}\r\n\r\n",
                    request.expected_rp_version
                )
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlChannelHandshakeRequest {
    pub host_id: String,
    pub host: String,
    pub platform: app_core::HostPlatform,
    pub session_nonce: [u8; SESSION_NONCE_LEN],
    pub expected_rp_version: String,
    pub reported_rp_version: Option<String>,
    pub mode: ControlSessionMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlChannelHandshakeOutcome {
    AwaitingLoginPin {
        message: String,
        application_reason: Option<String>,
    },
    Ready {
        message: String,
        application_reason: Option<String>,
    },
    Rejected {
        message: String,
        application_reason: Option<String>,
    },
}

pub trait ControlChannelTransport: Send + Sync {
    fn handshake(
        &self,
        request: &ControlChannelHandshakeRequest,
    ) -> Result<ControlChannelHandshakeOutcome, ControlProtocolError>;
}

pub trait ControlSignalSource: Send + Sync {
    fn poll_signal(&mut self) -> Result<Option<ControlSignal>, ControlProtocolError>;

    fn reset(&mut self) -> Result<(), ControlProtocolError> {
        Ok(())
    }
}

pub struct StubControlChannelTransport;

impl ControlChannelTransport for StubControlChannelTransport {
    fn handshake(
        &self,
        request: &ControlChannelHandshakeRequest,
    ) -> Result<ControlChannelHandshakeOutcome, ControlProtocolError> {
        Ok(match request.mode {
            ControlSessionMode::ReadyOnStart => ControlChannelHandshakeOutcome::Ready {
                message: "Control session authenticated and ready".to_string(),
                application_reason: None,
            },
            ControlSessionMode::FailOnStart => ControlChannelHandshakeOutcome::Rejected {
                message: "Control engine failed to establish control channel".to_string(),
                application_reason: Some("0x80108b00".to_string()),
            },
            _ => ControlChannelHandshakeOutcome::AwaitingLoginPin {
                message: "Control session requested login PIN".to_string(),
                application_reason: None,
            },
        })
    }
}

pub struct NoopControlSignalSource;

impl ControlSignalSource for NoopControlSignalSource {
    fn poll_signal(&mut self) -> Result<Option<ControlSignal>, ControlProtocolError> {
        Ok(None)
    }
}

#[derive(Clone)]
pub struct QueueControlSignalSink {
    queue: Arc<Mutex<VecDeque<ControlSignal>>>,
}

impl QueueControlSignalSink {
    pub fn push_signal(&self, signal: ControlSignal) -> Result<(), ControlProtocolError> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        if queue.len() >= CONTROL_SIGNAL_QUEUE_CAPACITY {
            return Err(ControlProtocolError::Unavailable);
        }
        queue.push_back(signal);
        Ok(())
    }
}

pub struct QueueControlSignalSource {
    queue: Arc<Mutex<VecDeque<ControlSignal>>>,
}

impl QueueControlSignalSource {
    pub fn new() -> (Self, QueueControlSignalSink) {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        (
            Self {
                queue: Arc::clone(&queue),
            },
            QueueControlSignalSink { queue },
        )
    }
}

impl ControlSignalSource for QueueControlSignalSource {
    fn poll_signal(&mut self) -> Result<Option<ControlSignal>, ControlProtocolError> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        Ok(queue.pop_front())
    }

    fn reset(&mut self) -> Result<(), ControlProtocolError> {
        let mut queue = self
            .queue
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?;
        queue.clear();
        Ok(())
    }
}

pub struct TcpSessionRequestTransport;

impl SessionRequestTransport for TcpSessionRequestTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, ControlProtocolError> {
        crate::lan::exchange_session(
            &request.host,
            request.port,
            &request.request_header_text,
            std::time::Instant::now() + Duration::from_secs(SESSION_REQUEST_TIMEOUT_SECS),
            &app_core::CancellationToken::default(),
        )
    }
}

impl std::fmt::Debug for SessionRequestTransportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionRequestTransportRequest([REDACTED])")
    }
}
