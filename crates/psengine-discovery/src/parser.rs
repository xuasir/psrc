//! DDP 响应与应用兼容映射；协议规格见 docs/protocol/discovery.md。

use crate::{DiscoveryProtocol, HostDiscoveryError};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

pub const MAX_DDP_RESPONSE_BYTES: usize = 8192;

const HOST_ID_ALIASES: &[&str] = &["host-id", "device-id", "hostid", "deviceid"];
const HOST_NAME_ALIASES: &[&str] = &["host-name", "device-name", "hostname"];
const HOST_TYPE_ALIASES: &[&str] = &["host-type", "device-type", "model"];
const PROTOCOL_ALIASES: &[&str] = &[
    "device-discovery-protocol-version",
    "protocol-version",
    "ddp-version",
];
const APP_NAME_ALIASES: &[&str] = &["running-app-name", "running-app", "app-name"];
const SYSTEM_VERSION_ALIASES: &[&str] = &["system-version", "system-ver"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdpResponseEnvelope {
    pub status_line: Option<String>,
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdpPowerState {
    Unknown,
    Ready,
    Standby,
}

/// 保留协议字段，供后续注册和会话选择实际能力及端口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdpHost {
    pub address: IpAddr,
    pub source_scope_id: Option<u32>,
    pub status_code: u16,
    pub power_state: DdpPowerState,
    pub host_id: String,
    pub host_name: Option<String>,
    pub host_type: Option<String>,
    pub platform: app_core::HostPlatform,
    pub protocol_version: Option<String>,
    pub host_request_port: Option<u16>,
    pub system_version: Option<String>,
    pub running_app_title_id: Option<String>,
    pub running_app_name: Option<String>,
    pub confidence: u8,
}

impl DdpHost {
    pub fn to_host_draft(&self, seen_at: String) -> app_core::DiscoveredHostDraft {
        let state = match self.power_state {
            DdpPowerState::Ready => app_core::HostConnectionState::Ready,
            DdpPowerState::Standby => app_core::HostConnectionState::Standby,
            DdpPowerState::Unknown => app_core::HostConnectionState::Offline,
        };
        let note = self
            .running_app_name
            .as_ref()
            .map(|name| format!("running app: {name}"))
            .or_else(|| {
                self.system_version
                    .as_ref()
                    .map(|version| format!("system version: {version}"))
            });
        app_core::DiscoveredHostDraft {
            id: self.host_id.clone(),
            name: self
                .host_name
                .clone()
                .unwrap_or_else(|| format!("PS Host {}", self.host_id)),
            address: match self.source_scope_id {
                Some(scope) => format!("{}%{scope}", self.address),
                None => self.address.to_string(),
            },
            platform: self.platform.clone(),
            state,
            capabilities: vec![
                app_core::HostCapability::LocalNetwork,
                app_core::HostCapability::Registration,
            ],
            labels: vec![
                "lan".to_string(),
                "ddp".to_string(),
                format!(
                    "proto:{}",
                    self.protocol_version.as_deref().unwrap_or("ddp-unknown")
                ),
                format!("confidence:{}", self.confidence),
            ],
            note,
            seen_at,
            protocol_data: app_core::HostDiscoveryProtocolData {
                host_id: Some(self.host_id.clone()),
                status_code: Some(self.status_code),
                protocol_version: self.protocol_version.clone(),
                host_request_port: self.host_request_port,
                system_version: self.system_version.clone(),
                running_app_title_id: self.running_app_title_id.clone(),
                running_app_name: self.running_app_name.clone(),
            },
        }
    }
}

pub fn parse_ddp_response_envelope(
    payload: &[u8],
) -> Result<DdpResponseEnvelope, HostDiscoveryError> {
    if payload.len() > MAX_DDP_RESPONSE_BYTES {
        return Err(parse_error("discovery response exceeds size limit"));
    }
    let payload = payload.strip_suffix(&[0]).unwrap_or(payload);
    if payload.contains(&0) {
        return Err(parse_error("discovery response contains an embedded NUL"));
    }
    let text =
        std::str::from_utf8(payload).map_err(|_| parse_error("response payload is not utf-8"))?;
    let mut lines = text.lines();
    let first_line = lines
        .next()
        .ok_or_else(|| parse_error("missing response status line"))?
        .trim();
    parse_status_code(first_line)?;
    let mut headers = HashMap::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| parse_error("invalid response header"))?;
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(parse_error("invalid response header name"));
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim().trim_matches('"').to_string();
        if let Some(previous) = headers.insert(name, value.clone()) {
            if previous != value {
                return Err(parse_error("conflicting duplicate response header"));
            }
        }
    }
    Ok(DdpResponseEnvelope {
        status_line: Some(first_line.to_string()),
        headers,
    })
}

fn parse_status_code(line: &str) -> Result<u16, HostDiscoveryError> {
    let mut parts = line.split_ascii_whitespace();
    if !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
        return Err(parse_error("invalid response protocol"));
    }
    let code = parts
        .next()
        .ok_or_else(|| parse_error("missing response status code"))?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(parse_error("invalid response status code"));
    }
    let code = code
        .parse::<u16>()
        .map_err(|_| parse_error("invalid response status code"))?;
    if code < 100 {
        return Err(parse_error("invalid response status code"));
    }
    Ok(code)
}

fn value<'a>(headers: &'a HashMap<String, String>, aliases: &[&str]) -> Option<&'a str> {
    aliases.iter().find_map(|alias| {
        headers
            .get(*alias)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    })
}

fn text_value(headers: &HashMap<String, String>, aliases: &[&str]) -> Option<String> {
    value(headers, aliases).map(str::to_string)
}

fn parse_platform(
    protocol_version: Option<&str>,
    host_type: Option<&str>,
) -> app_core::HostPlatform {
    match protocol_version.and_then(DiscoveryProtocol::from_version) {
        Some(DiscoveryProtocol::Ps4) => return app_core::HostPlatform::Ps4,
        Some(DiscoveryProtocol::Ps5) => return app_core::HostPlatform::Ps5,
        None => {}
    }
    let host_type = host_type.unwrap_or("").to_ascii_lowercase();
    if host_type.contains("ps5") {
        app_core::HostPlatform::Ps5
    } else if host_type.contains("ps4") {
        app_core::HostPlatform::Ps4
    } else {
        app_core::HostPlatform::Unknown
    }
}

fn request_port(value: &str) -> Result<u16, HostDiscoveryError> {
    let port = if let Some(digits) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u16::from_str_radix(digits, 16)
    } else {
        value.parse::<u16>()
    }
    .map_err(|_| parse_error("invalid host request port"))?;
    if port == 0 {
        return Err(parse_error("host request port must be nonzero"));
    }
    Ok(port)
}

pub fn parse_ddp_response(
    payload: &[u8],
    source_ip: IpAddr,
) -> Result<DdpHost, HostDiscoveryError> {
    let envelope = parse_ddp_response_envelope(payload)?;
    let status_code = parse_status_code(envelope.status_line.as_deref().unwrap_or(""))?;
    let headers = &envelope.headers;
    let host_id = text_value(headers, HOST_ID_ALIASES)
        .ok_or_else(|| parse_error("missing host-id header"))?;
    let host_name = text_value(headers, HOST_NAME_ALIASES);
    let host_type = text_value(headers, HOST_TYPE_ALIASES);
    let protocol_version = text_value(headers, PROTOCOL_ALIASES);
    let system_version = text_value(headers, SYSTEM_VERSION_ALIASES);
    let power_state = match status_code {
        200 => DdpPowerState::Ready,
        620 => DdpPowerState::Standby,
        _ => DdpPowerState::Unknown,
    };
    let confidence = (50u8
        + u8::from(host_name.is_some()) * 20
        + u8::from(host_type.is_some()) * 15
        + u8::from(protocol_version.is_some()) * 5
        + u8::from(system_version.is_some()) * 5
        + u8::from(power_state != DdpPowerState::Unknown) * 5)
        .min(100);
    Ok(DdpHost {
        address: source_ip,
        source_scope_id: None,
        status_code,
        power_state,
        host_id,
        host_name,
        platform: parse_platform(protocol_version.as_deref(), host_type.as_deref()),
        host_type,
        protocol_version,
        host_request_port: value(headers, &["host-request-port"])
            .map(request_port)
            .transpose()?,
        system_version,
        running_app_title_id: text_value(headers, &["running-app-titleid"]),
        running_app_name: text_value(headers, APP_NAME_ALIASES),
        confidence,
    })
}

pub fn parse_ddp_response_from(
    payload: &[u8],
    source: SocketAddr,
) -> Result<DdpHost, HostDiscoveryError> {
    let mut host = parse_ddp_response(payload, source.ip())?;
    if let SocketAddr::V6(source) = source {
        if source.scope_id() != 0 {
            host.source_scope_id = Some(source.scope_id());
        }
    }
    Ok(host)
}

pub fn parse_ddp_response_payload(
    payload: &[u8],
    source_ip: IpAddr,
) -> Result<app_core::DiscoveredHostDraft, HostDiscoveryError> {
    let host = parse_ddp_response(payload, source_ip)?;
    Ok(host.to_host_draft(chrono::Utc::now().to_rfc3339()))
}

fn parse_error(message: &str) -> HostDiscoveryError {
    HostDiscoveryError::Parse(message.to_string())
}
