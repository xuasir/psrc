//! 有截止时间和取消信号的 TCP I/O，规格见 docs/protocol/ctrl.md。
use super::factory::ControlStream;
use crate::{session::protocol, ControlProtocolError as Error};
use app_core::{CancellationToken, HostAddress};
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
pub(super) fn remaining(deadline: Instant, token: &CancellationToken) -> Result<Duration, Error> {
    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        Err(Error::Timeout)
    } else {
        Ok(duration)
    }
}
pub(super) fn retryable(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}
pub(super) fn network(e: std::io::Error) -> Error {
    Error::Network(e.to_string())
}
pub(super) fn remote_error(e: psengine_remote::RemoteError) -> Error {
    match e {
        psengine_remote::RemoteError::Cancelled => Error::Cancelled,
        psengine_remote::RemoteError::Timeout(_) => Error::Timeout,
        _ => Error::Network(e.to_string()),
    }
}
pub(super) fn connect(
    host: &str,
    port: u16,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<TcpStream, Error> {
    connect_with_policy(host, port, deadline, token, false)
}

pub(super) fn connect_control(
    host: &str,
    port: u16,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<TcpStream, Error> {
    connect_with_policy(host, port, deadline, token, true)
}

fn connect_with_policy(
    host: &str,
    port: u16,
    deadline: Instant,
    token: &CancellationToken,
    control_handoff: bool,
) -> Result<TcpStream, Error> {
    let host = HostAddress::parse(host).map_err(|e| Error::InvalidRequest(e.to_string()))?;
    remaining(deadline, token)?;
    let addresses: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(network)?
        .take(16)
        .collect();
    remaining(deadline, token)?;
    let mut last = Error::Network("会话地址解析缺少端点".into());
    let handoff_deadline = deadline.min(Instant::now() + Duration::from_secs(1));
    for address in addresses {
        loop {
            match TcpStream::connect_timeout(
                &address,
                remaining(deadline, token)?.min(Duration::from_millis(250)),
            ) {
                Ok(stream) => {
                    remaining(deadline, token)?;
                    stream
                        .set_read_timeout(Some(Duration::from_millis(25)))
                        .map_err(network)?;
                    stream
                        .set_write_timeout(Some(Duration::from_millis(25)))
                        .map_err(network)?;
                    stream.set_nodelay(true).map_err(network)?;
                    return Ok(stream);
                }
                Err(error) if retryable(&error) => continue,
                Err(error)
                    if control_handoff
                        && error.kind() == std::io::ErrorKind::ConnectionRefused
                        && Instant::now() < handoff_deadline =>
                {
                    // 复用已取得的 nonce，只等待控制监听，避免重新申请主机会话。
                    let wait = handoff_deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(25));
                    if token.wait_cancelled(wait) {
                        return Err(Error::Cancelled);
                    }
                    remaining(deadline, token)?;
                }
                Err(error) => {
                    last = network(error);
                    break;
                }
            }
        }
    }
    Err(last)
}
pub(super) fn write(
    stream: &mut ControlStream,
    mut bytes: &[u8],
    deadline: Instant,
    token: &CancellationToken,
) -> Result<(), Error> {
    while !bytes.is_empty() {
        remaining(deadline, token)?;
        let result = match stream {
            ControlStream::Tcp(stream) => stream.write(bytes),
            ControlStream::Rudp(stream) => {
                let count = stream.write_until(bytes, deadline).map_err(remote_error)?;
                bytes = &bytes[count..];
                continue;
            }
        };
        match result {
            Ok(0) => return Err(Error::Network("控制连接写入时关闭".into())),
            Ok(count) => bytes = &bytes[count..],
            Err(e) if retryable(&e) => {}
            Err(e) => return Err(network(e)),
        }
    }
    Ok(())
}
pub(super) fn read_header(
    stream: &mut impl Read,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<(String, Vec<u8>), Error> {
    let mut buffer = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        if let Some(end) = crate::find_http_header_end(&buffer) {
            if end > 8192 {
                return Err(protocol("控制响应头超长"));
            }
            let header = std::str::from_utf8(&buffer[..end])
                .map_err(|_| protocol("控制响应头需要 UTF-8"))?
                .to_string();
            return Ok((header, buffer[end..].to_vec()));
        }
        if buffer.len() >= 8192 {
            return Err(protocol("控制响应头超长"));
        }
        remaining(deadline, token)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err(protocol("控制响应头截断")),
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(e) if retryable(&e) => {}
            Err(e) => return Err(network(e)),
        }
    }
}
pub(crate) fn exchange_session(
    host: &str,
    port: u16,
    header: &str,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<String, Error> {
    let mut stream = ControlStream::Tcp(connect(host, port, deadline, token)?);
    write(&mut stream, header.as_bytes(), deadline, token)?;
    Ok(read_header(&mut stream, deadline, token)?.0)
}
