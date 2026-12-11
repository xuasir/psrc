//! TCP/RUDP连接工厂，规格见 docs/protocol/ctrl.md 与 rudp.md。
use super::{io, remote::TransportConfig};
use crate::{session, ControlProtocolError as Error};
use app_core::{CancellationToken, SessionLaunchRequest};
use psengine_remote::rudp::{Connection, HandshakeSeed, RudpStream};
use std::{
    io::Read,
    net::{SocketAddr, TcpStream, UdpSocket},
    time::Instant,
};

pub(super) enum ControlStream {
    Tcp(TcpStream),
    Rudp(RudpStream),
}
impl ControlStream {
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Rudp(_))
    }
    pub fn peer_addr(&self) -> Result<SocketAddr, Error> {
        match self {
            Self::Tcp(s) => s.peer_addr().map_err(io::network),
            Self::Rudp(s) => s.peer_addr().map_err(io::remote_error),
        }
    }
    pub fn accept_header(&mut self, deadline: Instant) -> Result<(), Error> {
        match self {
            Self::Tcp(_) => Ok(()),
            Self::Rudp(s) => s.accept_control_header(deadline).map_err(io::remote_error),
        }
    }
    pub fn request_switch(&mut self, deadline: Instant) -> Result<(), Error> {
        match self {
            Self::Tcp(_) => Err(Error::InvalidPhase("RUDP承载支持远程切换".into())),
            Self::Rudp(s) => s
                .request_switch(deadline)
                .map(|_| ())
                .map_err(io::remote_error),
        }
    }
    pub fn take_event(&mut self) -> Option<psengine_remote::rudp::Event> {
        match self {
            Self::Tcp(_) => None,
            Self::Rudp(s) => s.take_event(),
        }
    }
}
impl Read for ControlStream {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(bytes),
            Self::Rudp(s) => s.read(bytes),
        }
    }
}
pub(super) struct Factory {
    socket: Option<(UdpSocket, HandshakeSeed)>,
    config: Option<psengine_remote::rudp::Config>,
}
impl Factory {
    pub fn prepare(
        transport: TransportConfig,
        launch: &SessionLaunchRequest,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self, Error> {
        match transport {
            TransportConfig::Tcp => Ok(Self {
                socket: None,
                config: None,
            }),
            TransportConfig::Remote {
                factory,
                config,
                seed,
            } => {
                let socket = factory.prepare(launch, deadline, token)?;
                io::remaining(deadline, token)?;
                socket.peer_addr().map_err(io::network)?;
                let seed = match seed {
                    Some(seed) => seed,
                    None => HandshakeSeed::random().map_err(io::remote_error)?,
                };
                Ok(Self {
                    socket: Some((socket, seed)),
                    config: Some(config),
                })
            }
        }
    }
    pub fn endpoint(&self, host: &str, port: u16) -> Result<(String, u16), Error> {
        match &self.socket {
            Some((socket, _)) => {
                let peer = socket.peer_addr().map_err(io::network)?;
                Ok((peer.ip().to_string(), peer.port()))
            }
            None => Ok((host.into(), port)),
        }
    }
    pub fn connect(
        &mut self,
        host: &str,
        port: u16,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ControlStream, Error> {
        if let Some(config) = &self.config {
            let (socket, seed) = self
                .socket
                .take()
                .ok_or_else(|| Error::InvalidPhase("远程socket已移交".into()))?;
            let mut connection =
                Connection::new(socket, config.clone()).map_err(io::remote_error)?;
            connection
                .handshake(seed, deadline, token)
                .map_err(io::remote_error)?;
            Ok(ControlStream::Rudp(
                RudpStream::new(connection, token.clone()).map_err(io::remote_error)?,
            ))
        } else {
            Ok(ControlStream::Tcp(io::connect(
                host, port, deadline, token,
            )?))
        }
    }
    pub fn exchange_session(
        &mut self,
        host: &str,
        port: u16,
        request: &str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<String, Error> {
        let mut stream = self.connect(host, port, deadline, token)?;
        io::write(&mut stream, request.as_bytes(), deadline, token)?;
        let (header, tail) = io::read_header(&mut stream, deadline, token)?;
        if let ControlStream::Rudp(mut stream) = stream {
            // session 响应完整收齐后有限等待 FINISH，再交回原 socket 供 ctrl 握手。
            let (_, fields) = session::parse_http_headers(&header)?;
            if session::header(&fields, "transfer-encoding").is_some() {
                return Err(session::protocol("session需要Content-Length承载"));
            }
            let length = session::header(&fields, "content-length")
                .map(|v| v.parse::<usize>())
                .transpose()
                .map_err(|_| session::protocol("session Content-Length无效"))?
                .unwrap_or(0);
            if length > 65536 || tail.len() > length {
                return Err(session::protocol("session响应body超限"));
            }
            let mut received = tail.len();
            let mut chunk = [0; 4096];
            while received < length {
                io::remaining(deadline, token)?;
                let available = (length - received).min(chunk.len());
                match stream.read(&mut chunk[..available]) {
                    Ok(0) => return Err(session::protocol("session响应body截断")),
                    Ok(n) => received += n,
                    Err(e) if io::retryable(&e) => {}
                    Err(e) => return Err(io::network(e)),
                }
            }
            stream.finish_http(deadline).map_err(io::remote_error)?;
            self.socket = Some(stream.into_next_handshake().map_err(io::remote_error)?);
        }
        Ok(header)
    }

    pub fn connect_control(
        &mut self,
        host: &str,
        port: u16,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<ControlStream, Error> {
        if self.config.is_some() {
            let mut stream = self.connect(host, port, deadline, token)?;
            if let ControlStream::Rudp(s) = &mut stream {
                s.enable_control_frames();
            }
            Ok(stream)
        } else {
            Ok(ControlStream::Tcp(io::connect_control(
                host, port, deadline, token,
            )?))
        }
    }
}
