use crate::{
    prepare::platform_metadata, RegistrationArtifact, RegistrationHeader,
    RegistrationProtocolError, RegistrationResponseEnvelope,
};
use chrono::Utc;

fn parse_u32_auto(value: &str) -> Result<u32, RegistrationProtocolError> {
    let trimmed = value.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).map_err(|_| {
            RegistrationProtocolError::InvalidInput(
                "invalid RP-KeyType in registration response".to_string(),
            )
        })
    } else {
        trimmed.parse::<u32>().map_err(|_| {
            RegistrationProtocolError::InvalidInput(
                "invalid RP-KeyType in registration response".to_string(),
            )
        })
    }
}

fn decode_hex(value: &str, field: &str) -> Result<Vec<u8>, RegistrationProtocolError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() % 2 != 0 {
        return Err(RegistrationProtocolError::InvalidInput(format!(
            "invalid {field} in registration response"
        )));
    }
    let mut bytes = Vec::with_capacity(trimmed.len() / 2);
    let chars: Vec<char> = trimmed.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let hi = chars[index].to_digit(16).ok_or_else(|| {
            RegistrationProtocolError::InvalidInput(format!(
                "invalid {field} in registration response"
            ))
        })?;
        let lo = chars[index + 1].to_digit(16).ok_or_else(|| {
            RegistrationProtocolError::InvalidInput(format!(
                "invalid {field} in registration response"
            ))
        })?;
        bytes.push(((hi << 4) | lo) as u8);
        index += 2;
    }
    Ok(bytes)
}

fn bytes_to_hex_lower(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{:02x}", byte));
    }
    output
}

fn validate_hex_field(
    value: &str,
    field: &str,
    exact_len: Option<usize>,
    max_len: Option<usize>,
) -> Result<String, RegistrationProtocolError> {
    let bytes = decode_hex(value, field)?;
    if let Some(exact) = exact_len {
        if bytes.len() != exact {
            return Err(RegistrationProtocolError::InvalidInput(format!(
                "invalid {field} length in registration response"
            )));
        }
    }
    if let Some(max) = max_len {
        if bytes.len() > max {
            return Err(RegistrationProtocolError::InvalidInput(format!(
                "invalid {field} length in registration response"
            )));
        }
    }
    Ok(bytes_to_hex_lower(&bytes))
}

pub fn parse_response_envelope_from_header_text(
    header_text: &str,
) -> Result<RegistrationResponseEnvelope, RegistrationProtocolError> {
    let normalized = header_text.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    let status_line = lines.next().ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "missing status line in registration response header".to_string(),
        )
    })?;
    if status_line.trim().is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "missing status line in registration response header".to_string(),
        ));
    }

    let mut status_parts = status_line.split_whitespace();
    let _version = status_parts.next().ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "invalid status line in registration response header".to_string(),
        )
    })?;
    let status_code_text = status_parts.next().ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "invalid status line in registration response header".to_string(),
        )
    })?;
    let status_code = status_code_text.parse::<u16>().map_err(|_| {
        RegistrationProtocolError::InvalidInput(
            "invalid status code in registration response header".to_string(),
        )
    })?;

    let mut headers = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            break;
        }
        let (key, value) = line.split_once(':').ok_or_else(|| {
            RegistrationProtocolError::InvalidInput(
                "invalid header line in registration response header".to_string(),
            )
        })?;
        let key = key.trim();
        if key.is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "header key is empty in registration response header".to_string(),
            ));
        }
        headers.push(RegistrationHeader {
            key: key.to_string(),
            value: value.trim().to_string(),
        });
    }

    Ok(RegistrationResponseEnvelope {
        status_code,
        headers,
    })
}

pub fn parse_lan_response_artifact(
    host_id: &str,
    platform: app_core::HostPlatform,
    envelope: &RegistrationResponseEnvelope,
) -> Result<RegistrationArtifact, RegistrationProtocolError> {
    if envelope.status_code < 200 || envelope.status_code >= 300 {
        return Err(RegistrationProtocolError::InvalidInput(format!(
            "unexpected registration response status: {}",
            envelope.status_code
        )));
    }

    let metadata = platform_metadata(platform);
    let mut rp_regist_key = None;
    let mut rp_key = None;
    let mut rp_key_type = None;
    let mut server_mac = None;
    let mut server_nickname = None;
    let mut ap_ssid = None;
    let mut ap_bssid = None;
    let mut ap_key = None;
    let mut ap_name = None;

    for header in &envelope.headers {
        match header.key.as_str() {
            "RP-KeyType" => rp_key_type = Some(parse_u32_auto(&header.value)?),
            "RP-Key" => rp_key = Some(header.value.clone()),
            "AP-Ssid" => ap_ssid = Some(header.value.clone()),
            "AP-Bssid" => ap_bssid = Some(header.value.clone()),
            "AP-Key" => ap_key = Some(header.value.clone()),
            "AP-Name" => ap_name = Some(header.value.clone()),
            _ => {
                if header.key == metadata.regist_key_header {
                    rp_regist_key = Some(header.value.clone());
                } else if header.key == metadata.mac_header {
                    server_mac = Some(header.value.clone());
                } else if header.key == metadata.nickname_header {
                    server_nickname = Some(header.value.clone());
                }
            }
        }
    }

    let rp_regist_key = rp_regist_key.ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "missing regist key in registration response".to_string(),
        )
    })?;
    let rp_regist_key = validate_hex_field(&rp_regist_key, "RegistKey", None, Some(16))?;
    let rp_key = rp_key.ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "missing RP-Key in registration response".to_string(),
        )
    })?;
    let rp_key = validate_hex_field(&rp_key, "RP-Key", Some(16), None)?;
    let rp_key_type = rp_key_type.ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "missing RP-KeyType in registration response".to_string(),
        )
    })?;
    let server_mac = server_mac.ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "missing server mac in registration response".to_string(),
        )
    })?;
    let server_mac = validate_hex_field(&server_mac, "MAC Address", Some(6), None)?;

    Ok(RegistrationArtifact {
        host_id: host_id.to_string(),
        rp_regist_key,
        rp_key,
        rp_key_type,
        server_mac,
        server_nickname,
        ap_ssid,
        ap_bssid,
        ap_key,
        ap_name,
        completed_at: Utc::now().to_rfc3339(),
    })
}
