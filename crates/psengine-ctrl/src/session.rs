//! 会话 HTTP 规格见 docs/protocol/session-request.md。
use crate::*;
use app_core::{HostAddress, HostPlatform, RemotePlayProtocolProfile as Profile};

pub(crate) fn profile_for_version(platform: &HostPlatform, version: &str) -> Option<Profile> {
    match (platform, version) {
        (HostPlatform::Ps4, "8.0") => Some(Profile::Ps4V8),
        (HostPlatform::Ps4, "9.0") => Some(Profile::Ps4V9),
        (HostPlatform::Ps4, "10.0") => Some(Profile::Ps4V10),
        (HostPlatform::Ps5, "1.0") => Some(Profile::Ps5V1),
        _ => None,
    }
}
pub(crate) fn version(profile: Profile) -> &'static str {
    profile.rp_version().unwrap_or("8.0")
}
pub(crate) fn authority(host: &str, port: u16) -> Result<String, ControlProtocolError> {
    let address = HostAddress::parse(host)
        .map_err(|e| ControlProtocolError::InvalidRequest(e.to_string()))?;
    if port == 0 {
        return Err(ControlProtocolError::InvalidRequest(
            "会话端口需要非零值".into(),
        ));
    }
    Ok(if address.as_str().contains(':') {
        format!("[{}]:{port}", address.as_str())
    } else {
        format!("{}:{port}", address.as_str())
    })
}
pub(crate) fn decode_key(
    value: &str,
    exact: bool,
) -> Result<zeroize::Zeroizing<Vec<u8>>, ControlProtocolError> {
    if value.is_empty()
        || value.len() % 2 != 0
        || value.len() > 32
        || (exact && value.len() != 32)
        || !value.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(ControlProtocolError::InvalidRequest(
            "配对密钥需要有效长度的十六进制字节".into(),
        ));
    }
    Ok(zeroize::Zeroizing::new(
        (0..value.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&value[i..i + 2], 16).expect("validated hex"))
            .collect(),
    ))
}
pub fn build_session_request(
    input: &SessionRequestBuildInput,
) -> Result<SessionRequestBuildOutput, ControlProtocolError> {
    let authority = authority(&input.host, input.port)?;
    let profile = profile_for_version(&input.platform, &input.rp_version)
        .ok_or_else(|| ControlProtocolError::InvalidRequest("需要同平台的有效会话分档".into()))?;
    let key = decode_key(&input.rp_regist_key, false)?;
    let hex: String = key
        .iter()
        .take_while(|b| **b != 0)
        .map(|b| format!("{b:02x}"))
        .collect();
    let path = select_session_request_path(&input.platform, version(profile));
    Ok(SessionRequestBuildOutput { request_path: path.into(), request_header_text: format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: remoteplay Windows\r\nConnection: close\r\nContent-Length: 0\r\nRP-Registkey: {hex}\r\nRp-Version: {}\r\n\r\n", version(profile)) })
}

pub(crate) fn parse_http_headers(
    text: &str,
) -> Result<(u16, Vec<(String, String)>), ControlProtocolError> {
    if text.len() > 8192 || !text.ends_with("\r\n\r\n") {
        return Err(protocol("HTTP 头需要完整 CRLF 边界且长度至多 8192"));
    }
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split_whitespace();
    if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
        return Err(protocol("HTTP 版本无效"));
    }
    let status = parts.next().unwrap_or_default();
    if status.len() != 3 || !status.bytes().all(|b| b.is_ascii_digit()) {
        return Err(protocol("HTTP 状态码需要三位数字"));
    }
    let status = status.parse().map_err(|_| protocol("HTTP 状态码无效"))?;
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines.take_while(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once(':')
            .ok_or_else(|| protocol("HTTP 字段缺少分隔符"))?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
        {
            return Err(protocol("HTTP 字段含非法字符"));
        }
        // HTTP OWS 只包含 SP/HTAB，名称始终按原字节校验。
        let value = value.trim_matches([' ', '\t']);
        if let Some((_, previous)) = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
        {
            if previous != value {
                return Err(protocol("HTTP 重复字段冲突"));
            }
        } else {
            headers.push((key.to_ascii_lowercase(), value.into()));
        }
    }
    Ok((status, headers))
}
pub(crate) fn header(headers: &[(String, String)], key: &str) -> Option<String> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.clone())
}
pub(crate) fn protocol(message: &str) -> ControlProtocolError {
    ControlProtocolError::InvalidResponse(message.into())
}
pub fn parse_session_response_envelope_from_header_text(
    text: &str,
) -> Result<SessionResponseEnvelope, ControlProtocolError> {
    let (status_code, headers) = parse_http_headers(text)?;
    Ok(SessionResponseEnvelope {
        status_code,
        rp_nonce: header(&headers, "rp-nonce"),
        rp_version: header(&headers, "rp-version"),
        rp_application_reason: header(&headers, "rp-application-reason"),
    })
}
