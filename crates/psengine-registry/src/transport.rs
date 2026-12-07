//! LAN 注册专用 UDP 探测与 TCP 交换，规格见 docs/protocol/registration.md。
use crate::*;
use app_core::CancellationToken;
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct RegistrationNetworkConfig {
    pub total_timeout: Duration,
    pub search_timeout: Duration,
    pub settle_delay: Duration,
}
impl Default for RegistrationNetworkConfig {
    fn default() -> Self {
        Self {
            total_timeout: Duration::from_secs(8),
            search_timeout: Duration::from_secs(3),
            settle_delay: Duration::from_millis(100),
        }
    }
}
#[derive(Debug, Clone, Default)]
pub struct TcpLanRegistrationTransport {
    pub config: RegistrationNetworkConfig,
}

impl RegistrationTransport for TcpLanRegistrationTransport {
    fn exchange(
        &self,
        request: &RegistrationTransportRequest,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        self.exchange_cancellable(request, &CancellationToken::default())
    }
    fn exchange_cancellable(
        &self,
        request: &RegistrationTransportRequest,
        cancellation: &CancellationToken,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        if self.config.total_timeout.is_zero()
            || self.config.total_timeout > Duration::from_secs(60)
            || self.config.search_timeout.is_zero()
            || request.registration_port == 0
        {
            return Err(invalid("注册网络配置需要有效端口与 (0, 60s] 截止时间"));
        }
        if request.encrypted_request_payload_bytes.is_empty() {
            return Err(invalid("需要注册载荷"));
        }
        // 公共传输端口只接受已定义的 profile，保证头字段来自协议事实。
        let valid_profile = [
            RegistrationProtocolProfile::Ps4V8,
            RegistrationProtocolProfile::Ps4V9,
            RegistrationProtocolProfile::Ps4V10,
            RegistrationProtocolProfile::Ps5V1,
        ]
        .into_iter()
        .any(|profile| {
            request.request_path == profile.request_path()
                && request.platform_metadata == crate::prepare::platform_metadata(profile)
        });
        if !valid_profile {
            return Err(invalid("注册路径与协议字段需要匹配有效分档"));
        }
        if let Some(local) = &request.local_address {
            app_core::HostAddress::parse(local).map_err(|e| invalid(&e.to_string()))?;
        }
        let address = app_core::HostAddress::parse(&request.host_address)
            .map_err(|e| invalid(&e.to_string()))?;
        let deadline = Instant::now() + self.config.total_timeout;
        remaining(deadline, cancellation)?;
        let endpoints: Vec<_> = (address.as_str(), request.registration_port)
            .to_socket_addrs()
            .map_err(network)?
            .take(16)
            .collect();
        remaining(deadline, cancellation)?;
        let mut last_error = RegistrationProtocolError::Network("地址解析缺少目标".into());
        let mut target = None;
        for endpoint in endpoints {
            match probe(
                endpoint,
                &request.platform_metadata,
                deadline.min(Instant::now() + self.config.search_timeout),
                cancellation,
            ) {
                Ok(()) => {
                    target = Some(endpoint);
                    break;
                }
                Err(RegistrationProtocolError::Cancelled) => {
                    return Err(RegistrationProtocolError::Cancelled)
                }
                Err(error) => {
                    last_error = error;
                    remaining(deadline, cancellation)?;
                }
            }
        }
        let target = target.ok_or(last_error)?;
        let delay = self
            .config
            .settle_delay
            .min(remaining(deadline, cancellation)?);
        if cancellation.wait_cancelled(delay) {
            return Err(RegistrationProtocolError::Cancelled);
        }
        let mut stream = connect(target, deadline, cancellation)?;
        stream
            .set_read_timeout(Some(Duration::from_millis(25)))
            .map_err(network)?;
        stream
            .set_write_timeout(Some(Duration::from_millis(25)))
            .map_err(network)?;
        let local = request
            .local_address
            .clone()
            .unwrap_or(stream.local_addr().map_err(network)?.ip().to_string());
        let header = format_registration_header(
            &request.request_path,
            &local,
            request.encrypted_request_payload_bytes.len(),
            request.platform_metadata.rp_version.as_deref(),
        );
        write_fully(&mut stream, header.as_bytes(), deadline, cancellation)?;
        write_fully(
            &mut stream,
            &request.encrypted_request_payload_bytes,
            deadline,
            cancellation,
        )?;
        read_response(&mut stream, deadline, cancellation)
    }
}

pub(crate) fn format_registration_header(
    path: &str,
    local: &str,
    length: usize,
    version: Option<&str>,
) -> String {
    let mut header = format!("POST {path} HTTP/1.1\r\n HTTP/1.1\r\nHOST: {local}\r\nUser-Agent: remoteplay Windows\r\nConnection: close\r\nContent-Length: {length}\r\n");
    if let Some(version) = version {
        header.push_str(&format!("RP-Version: {version}\r\n"));
    }
    header.push_str("\r\n");
    header
}

fn probe(
    target: SocketAddr,
    metadata: &LanPlatformMetadata,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<(), RegistrationProtocolError> {
    remaining(deadline, cancellation)?;
    let bind = match target.ip() {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let socket = UdpSocket::bind(SocketAddr::new(bind, 0)).map_err(network)?;
    socket.connect(target).map_err(network)?;
    socket
        .set_read_timeout(Some(Duration::from_millis(25)))
        .map_err(network)?;
    socket
        .set_write_timeout(Some(Duration::from_millis(25)))
        .map_err(network)?;
    let ps5 = metadata.regist_key_header == "PS5-RegistKey";
    let search = if ps5 { b"SRC3\0" } else { b"SRC2\0" };
    if socket.send(search).map_err(network)? != search.len() {
        return Err(invalid("注册 UDP 发送长度异常"));
    }
    let expected = if ps5 { b"RES3" } else { b"RES2" };
    let mut bytes = [0; 256];
    let mut packets = 0;
    while packets < 64 {
        remaining(deadline, cancellation)?;
        match socket.recv(&mut bytes) {
            Ok(n) if bytes[..n].starts_with(expected) => return Ok(()),
            Ok(_) => {
                packets += 1;
            }
            Err(e) if retryable(&e) => continue,
            Err(e) => return Err(network(e)),
        }
    }
    Err(invalid("注册 UDP 响应数量达到上限"))
}

fn connect(
    target: SocketAddr,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<TcpStream, RegistrationProtocolError> {
    loop {
        let timeout = remaining(deadline, cancellation)?.min(Duration::from_millis(250));
        match TcpStream::connect_timeout(&target, timeout) {
            Ok(stream) => {
                remaining(deadline, cancellation)?;
                return Ok(stream);
            }
            Err(e) if retryable(&e) => continue,
            Err(e) => return Err(network(e)),
        }
    }
}

fn write_fully(
    stream: &mut TcpStream,
    mut bytes: &[u8],
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<(), RegistrationProtocolError> {
    while !bytes.is_empty() {
        remaining(deadline, cancellation)?;
        match stream.write(bytes) {
            Ok(0) => return Err(invalid("注册连接在写入时关闭")),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if retryable(&e) => continue,
            Err(e) => return Err(network(e)),
        }
    }
    Ok(())
}

pub(crate) fn read_response(
    stream: &mut impl Read,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    let mut chunk = [0; 1024];
    let (header_end, envelope) = loop {
        if let Some(end) = bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|i| i + 4)
        {
            if end > 8192 {
                return Err(invalid("注册响应头超长"));
            }
            let text =
                std::str::from_utf8(&bytes[..end]).map_err(|_| invalid("注册响应头需要 UTF-8"))?;
            break (end, parse_response_envelope_from_header_text(text)?);
        }
        if bytes.len() >= 8192 {
            return Err(invalid("注册响应头超长"));
        }
        read_chunk(stream, &mut bytes, &mut chunk, deadline, cancellation)?;
    };
    if envelope.status_code != 200 {
        return Ok(RegistrationTransportResponse {
            status_code: envelope.status_code,
            response_headers: envelope.headers,
            encrypted_response_payload_bytes: vec![],
            response_counter: 0,
        });
    }
    if envelope
        .headers
        .iter()
        .any(|h| h.key.eq_ignore_ascii_case("Transfer-Encoding"))
    {
        return Err(invalid("注册HTTP需要Content-Length承载"));
    }
    let length = envelope
        .headers
        .iter()
        .find(|h| h.key.eq_ignore_ascii_case("Content-Length"))
        .ok_or_else(|| invalid("注册响应缺少 Content-Length"))?
        .value
        .parse::<usize>()
        .map_err(|_| invalid("注册响应 Content-Length 格式错误"))?;
    if length == 0 || length > 64 * 1024 {
        return Err(invalid("注册响应体长度需要 1..=65536"));
    }
    while bytes.len() < header_end + length {
        read_chunk(stream, &mut bytes, &mut chunk, deadline, cancellation)?;
    }
    if bytes.len() != header_end + length {
        return Err(invalid("注册响应体长度冲突"));
    }
    Ok(RegistrationTransportResponse {
        status_code: 200,
        response_headers: envelope.headers,
        encrypted_response_payload_bytes: bytes[header_end..header_end + length].to_vec(),
        response_counter: 0,
    })
}

fn read_chunk(
    stream: &mut impl Read,
    bytes: &mut Vec<u8>,
    chunk: &mut [u8],
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<(), RegistrationProtocolError> {
    loop {
        remaining(deadline, cancellation)?;
        match stream.read(chunk) {
            Ok(0) => return Err(invalid("注册响应截断")),
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                return Ok(());
            }
            Err(e) if retryable(&e) => continue,
            Err(_) if cancellation.is_cancelled() => {
                return Err(RegistrationProtocolError::Cancelled)
            }
            Err(e) => return Err(network(e)),
        }
    }
}
fn remaining(
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<Duration, RegistrationProtocolError> {
    if cancellation.is_cancelled() {
        return Err(RegistrationProtocolError::Cancelled);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err(RegistrationProtocolError::Timeout)
    } else {
        Ok(remaining)
    }
}
fn retryable(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}
fn network(e: std::io::Error) -> RegistrationProtocolError {
    RegistrationProtocolError::Network(e.to_string())
}
fn invalid(message: &str) -> RegistrationProtocolError {
    RegistrationProtocolError::InvalidInput(message.into())
}
