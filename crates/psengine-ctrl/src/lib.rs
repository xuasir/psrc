mod engine;

pub use engine::StatefulControlSessionEngine;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum ControlProtocolError {
    #[error("Invalid control request: {0}")]
    InvalidRequest(String),
    #[error("Invalid control phase: {0}")]
    InvalidPhase(String),
    #[error("Control engine unavailable")]
    Unavailable,
}

const SESSION_REQUEST_PORT: u16 = 9295;
const SESSION_NONCE_LEN: usize = 16;
const SESSION_REQUEST_TIMEOUT_SECS: u64 = 5;
const SESSION_RESPONSE_HEADER_MAX_BYTES: usize = 8192;
const SESSION_TRANSPORT_RETRY_LIMIT: usize = 1;
const CONTROL_CHANNEL_HANDSHAKE_RETRY_LIMIT: usize = 1;
const CONTROL_CHANNEL_HANDSHAKE_PORT: u16 = 9295;
const RESUME_ATTEMPT_LIMIT: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSessionStartRequest {
    pub launch_request: app_core::SessionLaunchRequest,
    pub host_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSignal {
    LoginPinRequested { pin_incorrect: bool },
    Authenticated,
    TransportInterrupted { reason: String },
    TransportRestored,
    Disconnected { reason: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSessionCommand {
    Start(ControlSessionStartRequest),
    SubmitLoginPin { pin: String },
    ReportTransportInterruption { reason: String },
    Resume,
    ApplySignal { signal: ControlSignal },
    PollControlSignal,
    Disconnect,
    CancelPending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSessionExecutionResult {
    Connecting {
        host_id: String,
        at: String,
        message: String,
    },
    Authenticating {
        host_id: String,
        at: String,
        message: String,
    },
    AwaitingLoginPin {
        host_id: String,
        at: String,
        message: String,
        pin_incorrect: bool,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
    },
    Ready {
        host_id: String,
        at: String,
        message: String,
    },
    Interrupted {
        host_id: String,
        at: String,
        message: String,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
        interruption_reason: Option<String>,
        resume_attempt: u32,
        resume_attempt_limit: u32,
    },
    Noop {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Cancelled {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Disconnected {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Failed {
        host_id: Option<String>,
        at: String,
        message: String,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequestBuildInput {
    pub host: String,
    pub port: u16,
    pub platform: app_core::HostPlatform,
    pub rp_regist_key: String,
    pub rp_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequestBuildOutput {
    pub request_path: String,
    pub request_header_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionResponseEnvelope {
    pub status_code: u16,
    pub rp_nonce: Option<String>,
    pub rp_version: Option<String>,
    pub rp_application_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRequestResult {
    Success {
        nonce: [u8; SESSION_NONCE_LEN],
        reported_rp_version: Option<String>,
    },
    NonceInvalid {
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
        message: String,
    },
    VersionMismatch {
        reported_rp_version: String,
        application_reason: Option<String>,
    },
    ApplicationRejected {
        application_reason: String,
        reported_rp_version: Option<String>,
    },
    HeaderInvalid {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

pub struct TcpControlChannelTransport;

impl ControlChannelTransport for TcpControlChannelTransport {
    fn handshake(
        &self,
        request: &ControlChannelHandshakeRequest,
    ) -> Result<ControlChannelHandshakeOutcome, ControlProtocolError> {
        let mut addresses = (request.host.as_str(), CONTROL_CHANNEL_HANDSHAKE_PORT)
            .to_socket_addrs()
            .map_err(|error| {
                ControlProtocolError::InvalidRequest(format!(
                    "control channel address resolve failed: {error}"
                ))
            })?;
        let address = addresses.next().ok_or_else(|| {
            ControlProtocolError::InvalidRequest(
                "control channel address resolve returned no endpoint".to_string(),
            )
        })?;

        let mut stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(SESSION_REQUEST_TIMEOUT_SECS))
                .map_err(|_| ControlProtocolError::Unavailable)?;
        let timeout = Some(Duration::from_secs(SESSION_REQUEST_TIMEOUT_SECS));
        stream
            .set_read_timeout(timeout)
            .map_err(|_| ControlProtocolError::Unavailable)?;
        stream
            .set_write_timeout(timeout)
            .map_err(|_| ControlProtocolError::Unavailable)?;

        // 目前仅建立 TCP 探测边界，真实 ctrl 协议握手后续替换在 transport 内部实现。
        stream
            .write_all(b"CTRL-HANDSHAKE-PROBE\r\n")
            .map_err(|_| ControlProtocolError::Unavailable)?;
        stream
            .flush()
            .map_err(|_| ControlProtocolError::Unavailable)?;

        Ok(ControlChannelHandshakeOutcome::AwaitingLoginPin {
            message:
                "Control channel TCP handshake probe completed (placeholder), awaiting login PIN"
                    .to_string(),
            application_reason: None,
        })
    }
}

pub struct TcpSessionRequestTransport;

impl SessionRequestTransport for TcpSessionRequestTransport {
    fn exchange(
        &self,
        request: &SessionRequestTransportRequest,
    ) -> Result<String, ControlProtocolError> {
        let mut addresses = (request.host.as_str(), request.port)
            .to_socket_addrs()
            .map_err(|error| {
                ControlProtocolError::InvalidRequest(format!(
                    "session request address resolve failed: {error}"
                ))
            })?;
        let address = addresses.next().ok_or_else(|| {
            ControlProtocolError::InvalidRequest(
                "session request address resolve returned no endpoint".to_string(),
            )
        })?;

        let mut stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(SESSION_REQUEST_TIMEOUT_SECS))
                .map_err(|_| ControlProtocolError::Unavailable)?;
        let timeout = Some(Duration::from_secs(SESSION_REQUEST_TIMEOUT_SECS));
        stream
            .set_read_timeout(timeout)
            .map_err(|_| ControlProtocolError::Unavailable)?;
        stream
            .set_write_timeout(timeout)
            .map_err(|_| ControlProtocolError::Unavailable)?;

        stream
            .write_all(request.request_header_text.as_bytes())
            .map_err(|_| ControlProtocolError::Unavailable)?;
        stream
            .flush()
            .map_err(|_| ControlProtocolError::Unavailable)?;

        let mut buf = Vec::with_capacity(1024);
        let mut chunk = [0_u8; 1024];
        loop {
            let n = stream
                .read(&mut chunk)
                .map_err(|_| ControlProtocolError::Unavailable)?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > SESSION_RESPONSE_HEADER_MAX_BYTES {
                return Err(ControlProtocolError::InvalidRequest(
                    "session response header exceeded max size".to_string(),
                ));
            }
            if find_http_header_end(&buf).is_some() {
                break;
            }
        }

        let header_end = find_http_header_end(&buf).ok_or_else(|| {
            ControlProtocolError::InvalidRequest(
                "session response header is incomplete".to_string(),
            )
        })?;
        let header_bytes = &buf[..header_end];
        Ok(String::from_utf8_lossy(header_bytes).to_string())
    }
}

pub fn build_session_request(
    input: &SessionRequestBuildInput,
) -> Result<SessionRequestBuildOutput, ControlProtocolError> {
    if input.host.trim().is_empty() {
        return Err(ControlProtocolError::InvalidRequest(
            "session request host is required".to_string(),
        ));
    }
    if input.rp_regist_key.trim().is_empty() {
        return Err(ControlProtocolError::InvalidRequest(
            "session request registration key is required".to_string(),
        ));
    }
    if input.rp_version.trim().is_empty() {
        return Err(ControlProtocolError::InvalidRequest(
            "session request rp version is required".to_string(),
        ));
    }

    let request_path = select_session_request_path(&input.platform, &input.rp_version).to_string();
    let request_header_text = format!(
        "GET {path} HTTP/1.1\r\n\
Host: {host}:{port}\r\n\
User-Agent: remoteplay Windows\r\n\
Connection: close\r\n\
Content-Length: 0\r\n\
RP-Registkey: {regist_key}\r\n\
Rp-Version: {rp_version}\r\n\
\r\n",
        path = request_path,
        host = input.host,
        port = input.port,
        regist_key = input.rp_regist_key.trim(),
        rp_version = input.rp_version.trim(),
    );
    Ok(SessionRequestBuildOutput {
        request_path,
        request_header_text,
    })
}

pub fn parse_session_response_envelope_from_header_text(
    text: &str,
) -> Result<SessionResponseEnvelope, ControlProtocolError> {
    let normalized = text.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| ControlProtocolError::InvalidRequest("missing status line".to_string()))?;
    let mut status_tokens = status_line.split_whitespace();
    let _http = status_tokens
        .next()
        .ok_or_else(|| ControlProtocolError::InvalidRequest("invalid status line".to_string()))?;
    let status_code = status_tokens
        .next()
        .ok_or_else(|| ControlProtocolError::InvalidRequest("missing status code".to_string()))?
        .parse::<u16>()
        .map_err(|_| ControlProtocolError::InvalidRequest("invalid status code".to_string()))?;

    let mut rp_nonce = None;
    let mut rp_version = None;
    let mut rp_application_reason = None;
    for line in lines {
        let header_line = line.trim();
        if header_line.is_empty() {
            break;
        }
        let mut pair = header_line.splitn(2, ':');
        let key = pair.next().map(str::trim).ok_or_else(|| {
            ControlProtocolError::InvalidRequest("invalid header line".to_string())
        })?;
        let value = pair.next().map(str::trim).ok_or_else(|| {
            ControlProtocolError::InvalidRequest("invalid header line".to_string())
        })?;
        if key.eq_ignore_ascii_case("RP-Nonce") {
            rp_nonce = Some(value.to_string());
        } else if key.eq_ignore_ascii_case("RP-Version") {
            rp_version = Some(value.to_string());
        } else if key.eq_ignore_ascii_case("RP-Application-Reason") {
            rp_application_reason = Some(value.to_string());
        }
    }

    Ok(SessionResponseEnvelope {
        status_code,
        rp_nonce,
        rp_version,
        rp_application_reason,
    })
}

pub fn evaluate_session_response(
    expected_rp_version: &str,
    envelope: SessionResponseEnvelope,
) -> SessionRequestResult {
    let reported_rp_version = envelope.rp_version.clone();
    if envelope.status_code == 200 {
        let nonce_text = match envelope.rp_nonce.clone() {
            Some(nonce) => nonce,
            None => {
                return SessionRequestResult::NonceInvalid {
                    reported_rp_version,
                    application_reason: envelope.rp_application_reason,
                    message: "session response missing RP-Nonce".to_string(),
                };
            }
        };
        return match decode_base64_nonce_fixed(&nonce_text) {
            Ok(nonce) => SessionRequestResult::Success {
                nonce,
                reported_rp_version,
            },
            Err(message) => SessionRequestResult::NonceInvalid {
                reported_rp_version,
                application_reason: envelope.rp_application_reason,
                message,
            },
        };
    }

    if let Some(server_version) = envelope.rp_version.clone() {
        if !expected_rp_version.trim().is_empty()
            && server_version.trim() != expected_rp_version.trim()
        {
            return SessionRequestResult::VersionMismatch {
                reported_rp_version: server_version,
                application_reason: envelope.rp_application_reason,
            };
        }
    }

    if let Some(reason) = envelope.rp_application_reason.clone() {
        return SessionRequestResult::ApplicationRejected {
            application_reason: reason,
            reported_rp_version,
        };
    }

    SessionRequestResult::HeaderInvalid {
        message: format!(
            "session response header invalid (status={}, rp-version={:?})",
            envelope.status_code, envelope.rp_version
        ),
    }
}

pub trait ControlSessionEngine: Send + Sync {
    fn execute(
        &mut self,
        command: ControlSessionCommand,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSessionMode {
    RequireLoginPinOnStart,
    ReadyOnStart,
    FailOnStart,
    VersionMismatchOnStart,
    InvalidNonceOnStart,
}

fn compute_retry_rp_version(current: &str, reported: &str) -> Option<String> {
    let trimmed = reported.trim();
    if trimmed.is_empty() {
        return None;
    }
    let retry = if trimmed == "5.0" { "9.0" } else { trimmed };
    if retry == current.trim() {
        None
    } else {
        Some(retry.to_string())
    }
}

fn select_session_request_path(
    platform: &app_core::HostPlatform,
    rp_version: &str,
) -> &'static str {
    match platform {
        app_core::HostPlatform::Ps5 => "/sie/ps5/rp/sess/init",
        app_core::HostPlatform::Ps4 => {
            let version = rp_version.trim();
            if version.starts_with("8.") || version.starts_with("9.") {
                "/sce/rp/session"
            } else {
                "/sie/ps4/rp/sess/init"
            }
        }
        app_core::HostPlatform::Unknown => "/sie/ps4/rp/sess/init",
    }
}

fn expected_rp_version_for_platform(platform: &app_core::HostPlatform) -> &'static str {
    match platform {
        app_core::HostPlatform::Ps5 => "10.0",
        app_core::HostPlatform::Ps4 => "9.0",
        app_core::HostPlatform::Unknown => "9.0",
    }
}

fn decode_base64_nonce_fixed(input: &str) -> Result<[u8; SESSION_NONCE_LEN], String> {
    let decoded = decode_base64_standard(input)?;
    if decoded.len() != SESSION_NONCE_LEN {
        return Err(format!(
            "session nonce length invalid, expected {}, got {}",
            SESSION_NONCE_LEN,
            decoded.len()
        ));
    }
    let mut nonce = [0_u8; SESSION_NONCE_LEN];
    nonce.copy_from_slice(&decoded);
    Ok(nonce)
}

fn decode_base64_standard(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.trim().as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return Err("session nonce base64 format invalid".to_string());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let mut values = [0_u8; 4];
        let mut padding = 0_usize;
        for (idx, &ch) in chunk.iter().enumerate() {
            values[idx] = match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => {
                    padding += 1;
                    0
                }
                _ => return Err("session nonce base64 contains invalid character".to_string()),
            };
        }
        if padding > 2 {
            return Err("session nonce base64 padding invalid".to_string());
        }
        let triple = ((values[0] as u32) << 18)
            | ((values[1] as u32) << 12)
            | ((values[2] as u32) << 6)
            | (values[3] as u32);
        out.push(((triple >> 16) & 0xff) as u8);
        if padding < 2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if padding < 1 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

fn find_http_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|idx| idx + 4)
}

#[cfg(test)]
mod tests;
