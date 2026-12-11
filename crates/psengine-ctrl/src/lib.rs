mod model;
pub use model::*;
mod features;
pub use features::*;
mod session;
pub use session::*;
mod lan;
pub use lan::{ControlNetworkConfig, LanControlSessionEngine, RemoteControlSocketFactory};
mod wire;
pub use wire::*;
mod engine;
mod transport;
pub use transport::*;

pub use engine::StatefulControlSessionEngine;

#[derive(Debug, thiserror::Error)]
pub enum ControlProtocolError {
    #[error("Invalid control request: {0}")]
    InvalidRequest(String),
    #[error("Invalid control phase: {0}")]
    InvalidPhase(String),
    #[error("Control engine unavailable")]
    Unavailable,
    #[error("控制连接已取消")]
    Cancelled,
    #[error("控制连接超时")]
    Timeout,
    #[error("控制连接网络失败：{0}")]
    Network(String),
    #[error("控制协议响应无效：{0}")]
    InvalidResponse(String),
    #[error("{hint}，HTTP {status_code}，原因 {application_reason:?}", hint = rejection_hint(.application_reason.as_deref()))]
    Rejected {
        status_code: u16,
        application_reason: Option<String>,
        reported_rp_version: Option<String>,
    },
}

fn rejection_hint(reason: Option<&str>) -> &'static str {
    if reason.is_some_and(|v| v.trim_start_matches("0x").eq_ignore_ascii_case("80108b10")) {
        "主机 Remote Play 正在使用，请结束其它串流会话后重试"
    } else {
        "主机拒绝控制连接"
    }
}

const SESSION_REQUEST_PORT: u16 = 9295;
const SESSION_NONCE_LEN: usize = 16;
const SESSION_REQUEST_TIMEOUT_SECS: u64 = 5;
const SESSION_TRANSPORT_RETRY_LIMIT: usize = 1;
const CONTROL_CHANNEL_HANDSHAKE_RETRY_LIMIT: usize = 1;
const RESUME_ATTEMPT_LIMIT: u32 = 3;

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

    if let Some(server_version) = envelope.rp_version.clone().filter(|_| {
        envelope
            .rp_application_reason
            .as_deref()
            .is_some_and(|reason| reason.eq_ignore_ascii_case("0x80108bff"))
    }) {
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
    fn install_remote_socket(
        &mut self,
        _socket: std::net::UdpSocket,
        _config: psengine_remote::rudp::Config,
    ) -> Result<(), ControlProtocolError> {
        Err(ControlProtocolError::Unavailable)
    }
    fn request_remote_switch(&mut self) -> Result<(), ControlProtocolError> {
        Err(ControlProtocolError::Unavailable)
    }
    fn remote_data_port_ready(&mut self) -> Result<(), ControlProtocolError> {
        Err(ControlProtocolError::Unavailable)
    }
    fn install_registered_socket(
        &mut self,
        socket: std::net::UdpSocket,
        config: psengine_remote::rudp::Config,
        _seed: psengine_remote::rudp::HandshakeSeed,
    ) -> Result<(), ControlProtocolError> {
        self.install_remote_socket(socket, config)
    }
    fn restore_lan_transport(&mut self) {}
    fn control_context(&self) -> Option<ControlSessionContext> {
        None
    }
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
        app_core::HostPlatform::Ps5 => "1.0",
        app_core::HostPlatform::Ps4 => "10.0",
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
    use base64::{engine::general_purpose::STANDARD, Engine};
    STANDARD
        .decode(input)
        .map_err(|_| "session nonce needs canonical standard Base64".into())
}

fn find_http_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|idx| idx + 4)
}

#[cfg(test)]
mod tests;
