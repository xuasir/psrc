//! 远程socket准备端口；复用同一控制worker，规格见 docs/protocol/rudp.md。
use super::{io, ControlNetworkConfig, Phase, WorkerCommand};
use crate::ControlProtocolError;
use app_core::{CancellationToken, SessionLaunchRequest};
use std::{
    net::UdpSocket,
    sync::{Arc, Mutex},
    time::Instant,
};

/// 上游为每次连接/恢复准备新socket；准备过程共享截止时间与取消令牌。
pub trait RemoteControlSocketFactory: Send + Sync {
    fn prepare(
        &self,
        launch: &SessionLaunchRequest,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<UdpSocket, ControlProtocolError>;
}
struct PreparedSocket(Mutex<Option<UdpSocket>>);
impl RemoteControlSocketFactory for PreparedSocket {
    fn prepare(
        &self,
        _: &SessionLaunchRequest,
        _: Instant,
        token: &CancellationToken,
    ) -> Result<UdpSocket, ControlProtocolError> {
        if token.is_cancelled() {
            return Err(ControlProtocolError::Cancelled);
        }
        self.0
            .lock()
            .map_err(|_| ControlProtocolError::Unavailable)?
            .take()
            .ok_or_else(|| ControlProtocolError::InvalidPhase("远程恢复需要重新准备socket".into()))
    }
}
#[derive(Clone, Default)]
pub(super) enum TransportConfig {
    #[default]
    Tcp,
    Remote {
        factory: Arc<dyn RemoteControlSocketFactory>,
        config: psengine_remote::rudp::Config,
    },
}
impl TransportConfig {
    pub fn prepared(socket: UdpSocket, config: psengine_remote::rudp::Config) -> Self {
        Self::Remote {
            factory: Arc::new(PreparedSocket(Mutex::new(Some(socket)))),
            config,
        }
    }
}

impl super::LanControlSessionEngine {
    pub fn with_remote_socket(
        socket: std::net::UdpSocket,
        network: ControlNetworkConfig,
        rudp: psengine_remote::rudp::Config,
    ) -> Result<Self, ControlProtocolError> {
        network.validate()?;
        rudp.validate().map_err(io::remote_error)?;
        socket.peer_addr().map_err(io::network)?;
        let mut engine = Self::with_config(network);
        engine.transport = TransportConfig::prepared(socket, rudp);
        Ok(engine)
    }
    pub fn with_remote_factory(
        factory: std::sync::Arc<dyn RemoteControlSocketFactory>,
        network: ControlNetworkConfig,
        rudp: psengine_remote::rudp::Config,
    ) -> Result<Self, ControlProtocolError> {
        network.validate()?;
        rudp.validate().map_err(io::remote_error)?;
        let mut engine = Self::with_config(network);
        engine.transport = TransportConfig::Remote {
            factory,
            config: rudp,
        };
        Ok(engine)
    }
    pub fn request_remote_switch(&mut self) -> Result<(), ControlProtocolError> {
        if self.remote_switch_pending
            || self.phase != Phase::Ready
            || !matches!(self.transport, TransportConfig::Remote { .. })
        {
            return Err(ControlProtocolError::InvalidPhase(
                "远程控制就绪后可请求切换".into(),
            ));
        }
        self.active
            .as_ref()
            .ok_or(ControlProtocolError::Unavailable)?
            .commands
            .try_send(WorkerCommand::RemoteSwitch)
            .map_err(|_| ControlProtocolError::Unavailable)?;
        self.remote_switch_pending = true;
        Ok(())
    }
}
