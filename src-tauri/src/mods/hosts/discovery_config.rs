use psengine_discovery::{DiscoveryConfig, DiscoveryProtocol, DiscoveryTarget, HostDiscoveryError};
use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;

/// 环境配置由宿主读取，协议核心接收显式配置。
pub(super) fn lan_discovery_config_from_env() -> Result<DiscoveryConfig, HostDiscoveryError> {
    let mut config = DiscoveryConfig::default();
    config.bind_address = read_or_default("PSRC_DISCOVERY_BIND_ADDR", config.bind_address)?;
    config.timeout = Duration::from_millis(read_or_default("PSRC_DISCOVERY_TIMEOUT_MS", 800u64)?);
    config.max_packets = read_or_default("PSRC_DISCOVERY_MAX_PACKETS", config.max_packets)?;
    let protocol = match std::env::var("PSRC_DISCOVERY_PROTOCOL") {
        Ok(value) => match value.to_ascii_lowercase().as_str() {
            "ps4" => Some(DiscoveryProtocol::Ps4),
            "ps5" => Some(DiscoveryProtocol::Ps5),
            _ => return Err(invalid_env("PSRC_DISCOVERY_PROTOCOL")),
        },
        Err(std::env::VarError::NotPresent) => None,
        Err(_) => return Err(invalid_env("PSRC_DISCOVERY_PROTOCOL")),
    };
    match std::env::var("PSRC_DISCOVERY_TARGET_ADDR") {
        Ok(value) => {
            let address: SocketAddr = value
                .parse()
                .map_err(|_| invalid_env("PSRC_DISCOVERY_TARGET_ADDR"))?;
            let protocol = protocol
                .or(match address.port() {
                    987 => Some(DiscoveryProtocol::Ps4),
                    9302 => Some(DiscoveryProtocol::Ps5),
                    _ => None,
                })
                .ok_or_else(|| {
                    HostDiscoveryError::InvalidConfig(
                        "custom discovery target port requires PSRC_DISCOVERY_PROTOCOL".to_string(),
                    )
                })?;
            config.targets = vec![DiscoveryTarget::new(address, protocol)];
        }
        Err(std::env::VarError::NotPresent) => {
            if let Some(protocol) = protocol {
                config.targets = vec![DiscoveryTarget::broadcast(protocol)];
            }
        }
        Err(_) => return Err(invalid_env("PSRC_DISCOVERY_TARGET_ADDR")),
    }
    Ok(config)
}

fn read_or_default<T: FromStr>(name: &str, default: T) -> Result<T, HostDiscoveryError> {
    match std::env::var(name) {
        Ok(value) => value.parse().map_err(|_| invalid_env(name)),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(_) => Err(invalid_env(name)),
    }
}

fn invalid_env(name: &str) -> HostDiscoveryError {
    HostDiscoveryError::InvalidConfig(format!("invalid {name}"))
}
