use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostAddress(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("主机地址需要有效的 IP 或 ASCII 主机名；地址与端口分别输入，链路本地 IPv6 需要 scope")]
pub struct HostAddressError;

impl HostAddress {
    pub fn parse(input: &str) -> Result<Self, HostAddressError> {
        let input = input.trim();
        if input.is_empty() || input.len() > 320 {
            return Err(HostAddressError);
        }
        let input = if input.starts_with('[') && input.ends_with(']') {
            &input[1..input.len() - 1]
        } else {
            input
        };
        let (host, scope) = match input.split_once('%') {
            Some((host, scope)) => {
                if scope.is_empty()
                    || scope.len() > 64
                    || !scope
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                {
                    return Err(HostAddressError);
                }
                (host, Some(scope))
            }
            None => (input, None),
        };
        if let Ok(ip) = host.parse::<IpAddr>() {
            if ip.is_unspecified() || ip.is_multicast() || ip == IpAddr::V4(Ipv4Addr::BROADCAST) {
                return Err(HostAddressError);
            }
            match (ip, scope) {
                (IpAddr::V4(_), Some(_)) => return Err(HostAddressError),
                (IpAddr::V6(ip), None) if ip.is_unicast_link_local() => {
                    return Err(HostAddressError)
                }
                _ => {}
            }
            return Ok(Self(match scope {
                Some(scope) => format!("{ip}%{scope}"),
                None => ip.to_string(),
            }));
        }
        // 数字点分地址按 IPv4 校验，避免无效 IP 被当成 DNS 名称。
        let dns = host.strip_suffix('.').unwrap_or(host);
        if scope.is_some()
            || dns.len() > 253
            || dns.is_empty()
            || dns.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || !dns.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.as_bytes()[0].is_ascii_alphanumeric()
                    && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(HostAddressError);
        }
        Ok(Self(dns.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for HostAddress {
    type Error = HostAddressError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<HostAddress> for String {
    fn from(value: HostAddress) -> Self {
        value.0
    }
}
