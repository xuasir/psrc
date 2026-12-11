//! 真实 LAN 控制会话，生命周期见 docs/protocol/ctrl.md。
mod factory;
mod io;
mod remote;
mod worker;
use crate::*;
use app_core::BackgroundTask;
pub use remote::RemoteControlSocketFactory;
use std::{
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Mutex,
    },
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Debug, Clone)]
pub struct ControlNetworkConfig {
    pub connect_timeout: Duration,
    pub authentication_timeout: Duration,
    pub idle_timeout: Duration,
    pub frame_timeout: Duration,
    pub write_timeout: Duration,
}
impl Default for ControlNetworkConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(8),
            authentication_timeout: Duration::from_secs(8),
            idle_timeout: Duration::from_secs(60),
            frame_timeout: Duration::from_secs(3),
            write_timeout: Duration::from_secs(2),
        }
    }
}
impl ControlNetworkConfig {
    fn validate(&self) -> Result<(), ControlProtocolError> {
        for duration in [
            self.connect_timeout,
            self.authentication_timeout,
            self.idle_timeout,
            self.frame_timeout,
            self.write_timeout,
        ] {
            if duration.is_zero() || duration > Duration::from_secs(120) {
                return Err(ControlProtocolError::InvalidRequest(
                    "控制截止时间需要 (0,120s]".into(),
                ));
            }
        }
        Ok(())
    }
}
enum WorkerCommand {
    Pin(Zeroizing<String>),
    Control(ControlCommand),
    RemoteSwitch,
    RemoteDataReady,
}
struct Active {
    _task: BackgroundTask,
    commands: SyncSender<WorkerCommand>,
    events: Mutex<Receiver<ControlSessionExecutionResult>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Connecting,
    Authenticating,
    WaitingPin,
    PinSubmitted,
    Ready,
    Interrupted,
    Failed,
}

pub struct LanControlSessionEngine {
    config: ControlNetworkConfig,
    transport: remote::TransportConfig,
    clock: app_core::ClockRef,
    active: Option<Active>,
    launch: Option<app_core::SessionLaunchRequest>,
    phase: Phase,
    resume_attempts: u32,
    context: Option<ControlSessionContext>,
    options: ControlSessionOptions,
    remote_switch_requested: bool,
}
impl Default for LanControlSessionEngine {
    fn default() -> Self {
        Self::with_config(ControlNetworkConfig::default())
    }
}
impl LanControlSessionEngine {
    pub fn with_config(config: ControlNetworkConfig) -> Self {
        Self {
            config,
            transport: remote::TransportConfig::Tcp,
            clock: app_core::system_clock(),
            active: None,
            launch: None,
            phase: Phase::Idle,
            resume_attempts: 0,
            context: None,
            options: ControlSessionOptions::default(),
            remote_switch_requested: false,
        }
    }
    pub fn set_clock(&mut self, clock: app_core::ClockRef) {
        self.clock = clock;
    }
    pub fn session_info(&self) -> Option<(String, Option<u8>, bool)> {
        let context = self.context.as_ref()?;
        Some((
            context.identity.as_ref()?.value.clone(),
            context.server_type,
            context.display_prohibited,
        ))
    }
    fn stop(&mut self) {
        self.active = None;
        self.context = None;
        self.remote_switch_requested = false;
    }
    fn noop(&self) -> ControlSessionExecutionResult {
        ControlSessionExecutionResult::Noop {
            host_id: self.launch.as_ref().map(|r| r.host_id.clone()),
            at: self.clock.now_rfc3339(),
            message: "等待主机控制报文".into(),
        }
    }
    fn start(
        &mut self,
        launch: app_core::SessionLaunchRequest,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        self.config.validate()?;
        let target = launch.target.as_ref().ok_or_else(|| {
            ControlProtocolError::InvalidRequest(
                "配对记录需要协议分档和会话端口，请补充主机准备或重新配对".into(),
            )
        })?;
        if target.profile.platform() != launch.platform
            || target.session_port == 0
            || launch.host_id.trim().is_empty()
        {
            return Err(ControlProtocolError::InvalidRequest(
                "配对目标的身份、端口与平台需要一致".into(),
            ));
        }
        session::authority(&launch.host_address, target.session_port)?;
        session::decode_key(&launch.credentials.rp_regist_key, false)?;
        session::decode_key(&launch.credentials.rp_key, true)?;
        self.options.validate(target.profile)?;
        self.stop();
        let (commands, command_rx) = mpsc::sync_channel(16);
        let (event_tx, events) = mpsc::sync_channel(64);
        let request = launch.clone();
        let clock = self.clock.clone();
        let config = self.config.clone();
        let options = self.options.clone();
        let transport = self.transport.clone();
        let task = BackgroundTask::spawn(move |token| {
            worker::run(
                request, config, transport, options, clock, command_rx, event_tx, token,
            )
        });
        self.active = Some(Active {
            _task: task,
            commands,
            events: Mutex::new(events),
        });
        self.phase = Phase::Connecting;
        let host_id = launch.host_id.clone();
        self.launch = Some(launch);
        Ok(ControlSessionExecutionResult::Connecting {
            host_id,
            at: self.clock.now_rfc3339(),
            message: "正在请求主机会话 nonce".into(),
        })
    }
    fn poll(&mut self) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        let event = self.active.as_ref().map(|active| {
            active
                .events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .try_recv()
        });
        let mut event = match event {
            Some(Ok(event)) => event,
            Some(Err(mpsc::TryRecvError::Disconnected)) => ControlSessionExecutionResult::Failed {
                host_id: self.launch.as_ref().map(|r| r.host_id.clone()),
                at: self.clock.now_rfc3339(),
                message: "控制后台已结束，事件通道关闭".into(),
                reported_rp_version: None,
                application_reason: None,
            },
            _ => return Ok(self.noop()),
        };
        if self.resume_attempts > 0 && self.resume_attempts < 3 {
            if let ControlSessionExecutionResult::Failed {
                host_id: Some(host_id),
                at,
                message,
                reported_rp_version,
                application_reason,
            } = event
            {
                event = ControlSessionExecutionResult::Interrupted {
                    host_id,
                    at,
                    interruption_reason: Some(message.clone()),
                    message,
                    reported_rp_version,
                    application_reason,
                    resume_attempt: self.resume_attempts,
                    resume_attempt_limit: 3,
                };
            }
        }
        match &event {
            ControlSessionExecutionResult::Authenticating { .. } => {
                self.phase = Phase::Authenticating
            }
            ControlSessionExecutionResult::AwaitingLoginPin { .. } => {
                self.phase = Phase::WaitingPin
            }
            ControlSessionExecutionResult::ControlReady { context, .. } => {
                self.phase = Phase::Ready;
                self.resume_attempts = 0;
                self.context = Some(context.clone());
            }
            ControlSessionExecutionResult::ProtocolEvent { context, .. } => {
                self.context = Some(context.clone())
            }
            ControlSessionExecutionResult::Interrupted { .. } => {
                self.phase = Phase::Interrupted;
                self.stop();
            }
            ControlSessionExecutionResult::Failed { .. } => {
                self.phase = Phase::Failed;
                self.stop();
                self.launch = None;
            }
            _ => {}
        }
        Ok(event)
    }
}
impl ControlSessionEngine for LanControlSessionEngine {
    fn install_remote_socket(
        &mut self,
        socket: std::net::UdpSocket,
        config: psengine_remote::rudp::Config,
    ) -> Result<(), ControlProtocolError> {
        self.prepare_remote_socket(socket, config, None)
    }
    fn install_registered_socket(
        &mut self,
        socket: std::net::UdpSocket,
        config: psengine_remote::rudp::Config,
        seed: psengine_remote::rudp::HandshakeSeed,
    ) -> Result<(), ControlProtocolError> {
        self.prepare_remote_socket(socket, config, Some(seed))
    }
    fn remote_data_port_ready(&mut self) -> Result<(), ControlProtocolError> {
        self.active
            .as_ref()
            .ok_or(ControlProtocolError::Unavailable)?
            .commands
            .try_send(WorkerCommand::RemoteDataReady)
            .map_err(|_| ControlProtocolError::Unavailable)
    }
    fn request_remote_switch(&mut self) -> Result<(), ControlProtocolError> {
        LanControlSessionEngine::request_remote_switch(self)
    }
    fn restore_lan_transport(&mut self) {
        self.stop();
        self.transport = remote::TransportConfig::Tcp;
    }
    fn control_context(&self) -> Option<ControlSessionContext> {
        self.context.clone()
    }
    fn execute(
        &mut self,
        command: ControlSessionCommand,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        match command {
            ControlSessionCommand::Configure(options) => {
                if !matches!(self.phase, Phase::Idle | Phase::Failed) {
                    return Err(ControlProtocolError::InvalidPhase(
                        "结束控制操作后可修改会话配置".into(),
                    ));
                }
                self.options = options;
                Ok(self.noop())
            }
            ControlSessionCommand::SendControl(command) => {
                if self.phase != Phase::Ready {
                    return Err(ControlProtocolError::InvalidPhase(
                        "控制就绪后可发送功能命令".into(),
                    ));
                }
                command.validate(
                    self.context
                        .as_ref()
                        .ok_or(ControlProtocolError::Unavailable)?,
                )?;
                self.active
                    .as_ref()
                    .ok_or(ControlProtocolError::Unavailable)?
                    .commands
                    .try_send(WorkerCommand::Control(command))
                    .map_err(|_| ControlProtocolError::Unavailable)?;
                Ok(self.noop())
            }
            ControlSessionCommand::Start(request) => {
                if !matches!(self.phase, Phase::Idle | Phase::Failed) {
                    return Err(ControlProtocolError::InvalidPhase(
                        "当前控制操作结束后可连接主机".into(),
                    ));
                }
                self.resume_attempts = 0;
                self.start(request.launch_request)
            }
            ControlSessionCommand::PollControlSignal => self.poll(),
            ControlSessionCommand::SubmitLoginPin { pin } => {
                let pin = Zeroizing::new(pin);
                if self.phase != Phase::WaitingPin {
                    return Err(ControlProtocolError::InvalidPhase(
                        "主机请求 PIN 后可提交".into(),
                    ));
                }
                if pin.len() != 4 || !pin.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(ControlProtocolError::InvalidRequest(
                        "登录 PIN 需要4个 ASCII 数字".into(),
                    ));
                }
                self.active
                    .as_ref()
                    .ok_or(ControlProtocolError::Unavailable)?
                    .commands
                    .try_send(WorkerCommand::Pin(pin))
                    .map_err(|_| ControlProtocolError::Unavailable)?;
                self.phase = Phase::PinSubmitted;
                Ok(ControlSessionExecutionResult::Authenticating {
                    host_id: self.launch.as_ref().unwrap().host_id.clone(),
                    at: self.clock.now_rfc3339(),
                    message: "登录 PIN 已提交，等待主机确认".into(),
                })
            }
            ControlSessionCommand::Disconnect | ControlSessionCommand::CancelPending => {
                self.stop();
                self.phase = Phase::Idle;
                self.resume_attempts = 0;
                let host_id = self.launch.take().map(|r| r.host_id);
                Ok(ControlSessionExecutionResult::Disconnected {
                    host_id,
                    at: self.clock.now_rfc3339(),
                    message: "控制连接已停止并回收".into(),
                })
            }
            ControlSessionCommand::Resume
            | ControlSessionCommand::ApplySignal {
                signal: ControlSignal::TransportRestored,
            } => {
                if self.phase != Phase::Interrupted {
                    return Err(ControlProtocolError::InvalidPhase(
                        "控制连接中断后可重新连接".into(),
                    ));
                }
                if self.resume_attempts >= 3 {
                    self.phase = Phase::Failed;
                    return Err(ControlProtocolError::InvalidPhase(
                        "控制连接恢复次数已达上限".into(),
                    ));
                }
                self.resume_attempts += 1;
                self.start(
                    self.launch
                        .clone()
                        .ok_or(ControlProtocolError::Unavailable)?,
                )
            }
            ControlSessionCommand::ReportTransportInterruption { reason }
            | ControlSessionCommand::ApplySignal {
                signal: ControlSignal::TransportInterrupted { reason },
            } => {
                if matches!(self.phase, Phase::Idle | Phase::Failed) {
                    return Err(ControlProtocolError::InvalidPhase(
                        "控制操作活跃时可报告中断".into(),
                    ));
                }
                self.stop();
                self.phase = Phase::Interrupted;
                Ok(ControlSessionExecutionResult::Interrupted {
                    host_id: self.launch.as_ref().unwrap().host_id.clone(),
                    at: self.clock.now_rfc3339(),
                    message: reason.clone(),
                    reported_rp_version: None,
                    application_reason: None,
                    interruption_reason: Some(reason),
                    resume_attempt: self.resume_attempts,
                    resume_attempt_limit: 3,
                })
            }
            ControlSessionCommand::ApplySignal {
                signal: ControlSignal::Disconnected { .. },
            } => self.execute(ControlSessionCommand::Disconnect),
            ControlSessionCommand::ApplySignal { .. } => Err(ControlProtocolError::InvalidRequest(
                "认证和 PIN 状态由主机控制报文确认".into(),
            )),
        }
    }
}
impl Drop for LanControlSessionEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) use io::exchange_session;
