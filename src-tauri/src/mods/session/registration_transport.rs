use psengine_registry::{
    parse_response_envelope_from_header_text, RegistrationProtocolError, RegistrationTransport,
    RegistrationTransportRequest, RegistrationTransportResponse,
};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const REGISTRATION_PORT: u16 = 9295;
const REGISTRATION_TIMEOUT_SECS: u64 = 5;
const REGISTRATION_RESPONSE_MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct TcpLanRegistrationTransport;

impl RegistrationTransport for TcpLanRegistrationTransport {
    fn exchange(
        &self,
        request: &RegistrationTransportRequest,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        validate_request(request)?;

        let request_header = rewrite_request_header(
            &request.request_header,
            &request.host_address,
            request.encrypted_request_payload_bytes.len(),
        )?;
        let mut addresses = (request.host_address.as_str(), REGISTRATION_PORT)
            .to_socket_addrs()
            .map_err(|error| {
                RegistrationProtocolError::InvalidInput(format!(
                    "registration address resolve failed: {error}"
                ))
            })?;
        let address = addresses.next().ok_or_else(|| {
            RegistrationProtocolError::InvalidInput(
                "registration address resolve returned no endpoint".to_string(),
            )
        })?;

        let mut stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(REGISTRATION_TIMEOUT_SECS))
                .map_err(|_| RegistrationProtocolError::Unavailable)?;
        let timeout = Some(Duration::from_secs(REGISTRATION_TIMEOUT_SECS));
        stream
            .set_read_timeout(timeout)
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        stream
            .set_write_timeout(timeout)
            .map_err(|_| RegistrationProtocolError::Unavailable)?;

        stream
            .write_all(request_header.as_bytes())
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        stream
            .write_all(&request.encrypted_request_payload_bytes)
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        stream
            .flush()
            .map_err(|_| RegistrationProtocolError::Unavailable)?;

        let (status_code, response_headers, body) = read_response_parts(&mut stream)?;
        Ok(RegistrationTransportResponse {
            status_code,
            response_headers,
            encrypted_response_payload_bytes: body,
            // 真实主机响应里目前未抽取计数器，由 decrypt 侧从 payload 自校验。
            response_counter: 0,
        })
    }
}

fn validate_request(
    request: &RegistrationTransportRequest,
) -> Result<(), RegistrationProtocolError> {
    if request.host_address.trim().is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "host address is required for registration transport".to_string(),
        ));
    }
    if request.encrypted_request_payload_bytes.is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "encrypted request payload is required for registration transport".to_string(),
        ));
    }
    Ok(())
}

fn read_response_parts(
    stream: &mut TcpStream,
) -> Result<(u16, Vec<psengine_registry::RegistrationHeader>, Vec<u8>), RegistrationProtocolError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0_u8; 1024];
    let mut header_end = None;
    let mut content_length = None;

    loop {
        let n = stream
            .read(&mut chunk)
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > REGISTRATION_RESPONSE_MAX_BYTES {
            return Err(RegistrationProtocolError::InvalidInput(
                "registration response exceeded max size".to_string(),
            ));
        }

        if header_end.is_none() {
            if let Some(end) = find_http_header_end(&buf) {
                content_length = parse_content_length(&buf[..end])?;
                header_end = Some(end);
            }
        }

        if let (Some(end), Some(length)) = (header_end, content_length) {
            if buf.len() >= end + length {
                break;
            }
        }
    }

    extract_response_parts_from_buffer(&buf)
}

fn rewrite_request_header(
    header: &str,
    host_address: &str,
    content_len: usize,
) -> Result<String, RegistrationProtocolError> {
    let normalized = header.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    let request_line = lines.next().ok_or_else(|| {
        RegistrationProtocolError::InvalidInput("registration request header is empty".to_string())
    })?;
    if request_line.trim().is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration request line is empty".to_string(),
        ));
    }

    let mut output_lines = vec![request_line.trim().to_string()];
    let mut has_host = false;
    let mut has_content_length = false;

    for raw_line in lines {
        let line = raw_line.trim();
        if line.is_empty() {
            break;
        }
        if line.to_ascii_lowercase().starts_with("host:") {
            output_lines.push(format!("HOST: {host_address}"));
            has_host = true;
            continue;
        }
        if line.to_ascii_lowercase().starts_with("content-length:") {
            output_lines.push(format!("Content-Length: {content_len}"));
            has_content_length = true;
            continue;
        }
        output_lines.push(line.to_string());
    }

    if !has_host {
        output_lines.push(format!("HOST: {host_address}"));
    }
    if !has_content_length {
        output_lines.push(format!("Content-Length: {content_len}"));
    }

    Ok(format!("{}\r\n\r\n", output_lines.join("\r\n")))
}

fn find_http_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
        .or_else(|| {
            buf.windows(2)
                .position(|window| window == b"\n\n")
                .map(|index| index + 2)
        })
}

fn parse_content_length(header_bytes: &[u8]) -> Result<Option<usize>, RegistrationProtocolError> {
    let header_text = String::from_utf8(header_bytes.to_vec()).map_err(|_| {
        RegistrationProtocolError::InvalidInput(
            "registration response header is not valid utf-8".to_string(),
        )
    })?;
    for line in header_text.replace("\r\n", "\n").lines() {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case("content-length") {
                let parsed = value.trim().parse::<usize>().map_err(|_| {
                    RegistrationProtocolError::InvalidInput(
                        "registration response content-length is invalid".to_string(),
                    )
                })?;
                return Ok(Some(parsed));
            }
        }
    }
    Ok(None)
}

fn extract_response_parts_from_buffer(
    raw: &[u8],
) -> Result<(u16, Vec<psengine_registry::RegistrationHeader>, Vec<u8>), RegistrationProtocolError> {
    let header_end = find_http_header_end(raw).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration response header is incomplete".to_string(),
        )
    })?;
    let header_text = String::from_utf8(raw[..header_end].to_vec()).map_err(|_| {
        RegistrationProtocolError::InvalidInput(
            "registration response header is not valid utf-8".to_string(),
        )
    })?;
    let envelope = parse_response_envelope_from_header_text(&header_text)?;
    let content_length = parse_content_length(&raw[..header_end])?;
    let body = if let Some(length) = content_length {
        if raw.len() < header_end + length {
            return Err(RegistrationProtocolError::InvalidInput(
                "registration response body is incomplete".to_string(),
            ));
        }
        raw[header_end..header_end + length].to_vec()
    } else {
        raw[header_end..].to_vec()
    };

    if body.is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration response body is empty".to_string(),
        ));
    }
    Ok((envelope.status_code, envelope.headers, body))
}

#[cfg(test)]
mod tests {
    use super::{extract_response_parts_from_buffer, rewrite_request_header};

    #[test]
    fn rewrite_request_header_should_patch_host_and_content_length() {
        let raw = "POST /sie/ps5/rp/sess/rgst HTTP/1.1\r\nHOST: 10.0.2.15\r\nUser-Agent: remoteplay Windows\r\nContent-Length: 42\r\n\r\n";
        let rewritten =
            rewrite_request_header(raw, "192.168.1.99", 128).expect("rewrite should succeed");
        assert!(rewritten.contains("HOST: 192.168.1.99\r\n"));
        assert!(rewritten.contains("Content-Length: 128\r\n"));
        assert!(rewritten.ends_with("\r\n\r\n"));
    }

    #[test]
    fn extract_response_parts_from_buffer_should_support_content_length() {
        let body = vec![1_u8, 2, 3, 4, 5];
        let mut raw =
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nRP-Application-Reason: 0x00\r\n\r\n".to_vec();
        raw.extend_from_slice(&body);
        let (status, headers, extracted) =
            extract_response_parts_from_buffer(&raw).expect("body extraction should succeed");
        assert_eq!(status, 200);
        assert_eq!(headers.len(), 2);
        assert_eq!(extracted, body);
    }

    #[test]
    fn extract_response_parts_from_buffer_should_support_eof_body_without_length() {
        let body = vec![9_u8, 8, 7, 6];
        let mut raw = b"HTTP/1.1 200 OK\r\nServer: pseg\r\n\r\n".to_vec();
        raw.extend_from_slice(&body);
        let (_, _, extracted) =
            extract_response_parts_from_buffer(&raw).expect("body extraction should succeed");
        assert_eq!(extracted, body);
    }
}
