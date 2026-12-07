use crate::RegistrationProtocolError;
use app_core::{HostAddress, HostConnectionState, HostDetail, HostPlatform};
use serde::{Deserialize, Serialize};

pub use app_core::RemotePlayProtocolProfile as RegistrationProtocolProfile;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct HostPreparationInput {
    pub profile: Option<RegistrationProtocolProfile>,
    pub registration_port: Option<u16>,
    pub session_port: Option<u16>,
    pub confirmations: HostPreparationConfirmations,
    pub replace_existing: bool,
    pub account_kind: RegistrationAccountKind,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationAccountKind {
    #[default]
    AccountId,
    OnlineId,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct HostPreparationConfirmations {
    pub remote_play_enabled: bool,
    pub account_matches: bool,
    pub pairing_screen_open: bool,
    pub console_ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HostPreparationRequirement {
    SelectProtocolProfile,
    EnableRemotePlay,
    ConfirmAccount,
    OpenPairingScreen,
    WakeAndDiscover,
    ConfirmConsoleReady,
    ConfirmReplacement,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostPreparation {
    pub host_id: String,
    pub device_id: Option<String>,
    pub display_name: String,
    pub address: HostAddress,
    pub registration_port: u16,
    pub session_port: u16,
    pub profile: Option<RegistrationProtocolProfile>,
    pub system_version: Option<String>,
    pub state: HostConnectionState,
    pub already_paired: bool,
    pub discovery_fresh: bool,
    pub ready: bool,
    pub requirements: Vec<HostPreparationRequirement>,
}

pub fn prepare_host(
    host: &HostDetail,
    input: &HostPreparationInput,
) -> Result<HostPreparation, RegistrationProtocolError> {
    prepare_host_at(host, input, &app_core::system_clock().now_rfc3339())
}

pub fn prepare_host_at(
    host: &HostDetail,
    input: &HostPreparationInput,
    now: &str,
) -> Result<HostPreparation, RegistrationProtocolError> {
    if host.id.trim().is_empty() || host.id.len() > 256 || host.id.chars().any(char::is_control) {
        return Err(invalid("主机记录 ID 需要有效的稳定标识"));
    }
    let address = HostAddress::parse(host.address.as_deref().unwrap_or(""))
        .map_err(|e| invalid(&e.to_string()))?;
    let facts = host.discovery.as_ref().map(|d| &d.protocol_data);
    let system_version = facts.and_then(|d| d.system_version.clone());
    let protocol = facts.and_then(|d| d.protocol_version.as_deref());
    let platform = match protocol {
        Some("00020020") => HostPlatform::Ps4,
        Some("00030010") => HostPlatform::Ps5,
        _ => host.platform.clone(),
    };
    if platform != HostPlatform::Unknown
        && host.platform != HostPlatform::Unknown
        && platform != host.platform
    {
        return Err(invalid("发现协议与主机平台冲突，请重新发现"));
    }
    let inferred = if protocol.is_some_and(|v| !matches!(v, "00020020" | "00030010")) {
        None
    } else {
        system_version
            .as_deref()
            .and_then(|v| RegistrationProtocolProfile::from_system_version(&platform, v))
    };
    if let Some(explicit) = input.profile {
        if platform != HostPlatform::Unknown && explicit.platform() != platform
            || inferred.is_some_and(|profile| profile != explicit)
        {
            return Err(invalid("所选协议分档与已探测主机冲突"));
        }
    }
    let profile = input.profile.or(inferred);
    if input.account_kind == RegistrationAccountKind::OnlineId
        && profile.is_some_and(|p| !p.accepts_online_id())
    {
        return Err(invalid("当前协议需要 Account ID"));
    }
    let registration_port = input.registration_port.unwrap_or(9295);
    // LAN 会话沿 TCP 9295；DDP 广播字段独立保留在发现资料中。
    let session_port = input.session_port.unwrap_or(9295);
    if registration_port == 0 || session_port == 0 {
        return Err(invalid("主机端口需要非零 u16 值"));
    }
    let discovery_fresh = host.discovery.as_ref().is_some_and(|d| d.is_fresh_at(now));
    let state = if matches!(
        host.state,
        HostConnectionState::Connecting | HostConnectionState::Connected
    ) {
        host.state.clone()
    } else {
        host.discovery
            .as_ref()
            .map(|d| {
                if discovery_fresh {
                    d.discovered_state.clone()
                } else {
                    HostConnectionState::Offline
                }
            })
            .unwrap_or_else(|| host.state.clone())
    };
    let already_paired = host.registration_record.is_some() || host.registered_at.is_some();
    let mut requirements = Vec::new();
    if profile.is_none() {
        requirements.push(HostPreparationRequirement::SelectProtocolProfile);
    }
    let confirmations = &input.confirmations;
    if !confirmations.remote_play_enabled {
        requirements.push(HostPreparationRequirement::EnableRemotePlay);
    }
    if !confirmations.account_matches {
        requirements.push(HostPreparationRequirement::ConfirmAccount);
    }
    if !confirmations.pairing_screen_open {
        requirements.push(HostPreparationRequirement::OpenPairingScreen);
    }
    match state {
        HostConnectionState::Standby => {
            requirements.push(HostPreparationRequirement::WakeAndDiscover)
        }
        HostConnectionState::Offline if !confirmations.console_ready => {
            requirements.push(HostPreparationRequirement::ConfirmConsoleReady)
        }
        HostConnectionState::Connecting | HostConnectionState::Connected => {
            return Err(invalid("主机会话结束后可开始配对"))
        }
        _ => {}
    }
    if already_paired && !input.replace_existing {
        requirements.push(HostPreparationRequirement::ConfirmReplacement);
    }
    Ok(HostPreparation {
        host_id: host.id.clone(),
        device_id: facts.and_then(|d| d.host_id.clone()),
        display_name: host.name.clone(),
        address,
        registration_port,
        session_port,
        profile,
        system_version,
        state,
        already_paired,
        discovery_fresh,
        ready: requirements.is_empty(),
        requirements,
    })
}

fn invalid(message: &str) -> RegistrationProtocolError {
    RegistrationProtocolError::InvalidInput(message.into())
}
