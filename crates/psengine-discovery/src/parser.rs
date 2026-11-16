use crate::HostDiscoveryError;
use chrono::Utc;
use std::collections::HashMap;
use std::net::IpAddr;

const HOST_ID_HEADER_ALIASES: &[&str] = &["host-id", "device-id", "hostid", "deviceid"];
const HOST_NAME_HEADER_ALIASES: &[&str] = &["host-name", "device-name", "hostname"];
const HOST_TYPE_HEADER_ALIASES: &[&str] = &["host-type", "device-type", "model"];
const HOST_STATUS_HEADER_ALIASES: &[&str] = &["host-status", "host-state", "state", "status"];
const PROTOCOL_HEADER_ALIASES: &[&str] = &[
    "device-discovery-protocol-version",
    "protocol-version",
    "ddp-version",
];
const RUNNING_APP_HEADER_ALIASES: &[&str] = &["running-app-name", "running-app", "app-name"];
const SYSTEM_VERSION_HEADER_ALIASES: &[&str] = &["system-version", "system-ver"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdpResponseEnvelope {
    pub status_line: Option<String>,
    pub headers: HashMap<String, String>,
}

pub fn parse_ddp_response_envelope(
    payload: &[u8],
) -> Result<DdpResponseEnvelope, HostDiscoveryError> {
    let text = std::str::from_utf8(payload)
        .map_err(|_| HostDiscoveryError::Parse("response payload is not utf-8".to_string()))?;

    let mut status_line: Option<String> = None;
    let mut header_map: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("HTTP/") {
            status_line = Some(line.to_string());
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            header_map.insert(
                name.trim().to_ascii_lowercase(),
                value.trim().trim_matches('"').to_string(),
            );
        }
    }

    Ok(DdpResponseEnvelope {
        status_line,
        headers: header_map,
    })
}

fn parse_platform(value: &str) -> app_core::HostPlatform {
    let normalized = value.to_ascii_lowercase();
    if normalized.contains("ps5") {
        return app_core::HostPlatform::Ps5;
    }
    if normalized.contains("ps4") {
        return app_core::HostPlatform::Ps4;
    }
    app_core::HostPlatform::Unknown
}

fn parse_state(value: &str) -> app_core::HostConnectionState {
    let normalized = value.to_ascii_lowercase();
    if normalized.contains("connecting") {
        return app_core::HostConnectionState::Connecting;
    }
    if normalized.contains("connected") {
        return app_core::HostConnectionState::Connected;
    }
    if normalized.contains("ready") || normalized.contains("standby") {
        return app_core::HostConnectionState::Ready;
    }
    if normalized.contains("awake")
        || normalized == "on"
        || normalized.ends_with("-on")
        || normalized.ends_with("_on")
    {
        return app_core::HostConnectionState::Ready;
    }
    app_core::HostConnectionState::Offline
}

fn find_first_header_value<'a>(
    headers: &'a HashMap<String, String>,
    aliases: &[&str],
) -> Option<&'a str> {
    aliases
        .iter()
        .find_map(|name| headers.get(*name))
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn compute_confidence(envelope: &DdpResponseEnvelope, headers: &HashMap<String, String>) -> u8 {
    let mut score: u8 = 30;
    if find_first_header_value(headers, HOST_ID_HEADER_ALIASES).is_some() {
        score = score.saturating_add(20);
    }
    if find_first_header_value(headers, HOST_NAME_HEADER_ALIASES).is_some() {
        score = score.saturating_add(20);
    }
    if find_first_header_value(headers, HOST_TYPE_HEADER_ALIASES).is_some() {
        score = score.saturating_add(15);
    }
    if find_first_header_value(headers, HOST_STATUS_HEADER_ALIASES).is_some() {
        score = score.saturating_add(15);
    }
    if find_first_header_value(headers, PROTOCOL_HEADER_ALIASES).is_some() {
        score = score.saturating_add(5);
    }
    if find_first_header_value(headers, SYSTEM_VERSION_HEADER_ALIASES).is_some() {
        score = score.saturating_add(5);
    }
    if envelope
        .status_line
        .as_deref()
        .map(|line| line.contains(" 200 "))
        .unwrap_or(false)
    {
        score = score.saturating_add(5);
    }
    score.min(100)
}

pub fn parse_ddp_response_payload(
    payload: &[u8],
    source_ip: IpAddr,
) -> Result<app_core::DiscoveredHostDraft, HostDiscoveryError> {
    let envelope = parse_ddp_response_envelope(payload)?;
    let confidence = compute_confidence(&envelope, &envelope.headers);
    let header_map = envelope.headers;

    let host_id = find_first_header_value(&header_map, HOST_ID_HEADER_ALIASES)
        .map(str::to_string)
        .ok_or_else(|| HostDiscoveryError::Parse("missing host-id header".to_string()))?;
    if host_id.trim().is_empty() {
        return Err(HostDiscoveryError::Parse(
            "host-id should not be empty".to_string(),
        ));
    }

    let host_name = find_first_header_value(&header_map, HOST_NAME_HEADER_ALIASES)
        .map(str::to_string)
        .unwrap_or_else(|| format!("PS Host {}", host_id));

    let host_type = find_first_header_value(&header_map, HOST_TYPE_HEADER_ALIASES)
        .map(str::to_string)
        .unwrap_or_else(|| "unknown".to_string());

    let host_status = find_first_header_value(&header_map, HOST_STATUS_HEADER_ALIASES)
        .map(str::to_string)
        .unwrap_or_else(|| "unknown".to_string());

    let note = find_first_header_value(&header_map, RUNNING_APP_HEADER_ALIASES)
        .map(|value| format!("running app: {value}"))
        .or_else(|| {
            find_first_header_value(&header_map, SYSTEM_VERSION_HEADER_ALIASES)
                .map(|value| format!("system version: {value}"))
        });

    let protocol = find_first_header_value(&header_map, PROTOCOL_HEADER_ALIASES)
        .map(str::to_string)
        .unwrap_or_else(|| "ddp-unknown".to_string());
    Ok(app_core::DiscoveredHostDraft {
        id: host_id,
        name: host_name,
        address: source_ip.to_string(),
        platform: parse_platform(&host_type),
        state: parse_state(&host_status),
        capabilities: vec![
            app_core::HostCapability::LocalNetwork,
            app_core::HostCapability::Registration,
        ],
        labels: vec![
            "lan".to_string(),
            "ddp".to_string(),
            format!("proto:{protocol}"),
            format!("confidence:{confidence}"),
        ],
        note,
        seen_at: Utc::now().to_rfc3339(),
    })
}
