//! 单一后台 worker 持有控制 socket，规格见 docs/protocol/ctrl.md。
use super::{
    factory::{ControlStream, Factory},
    io,
    remote::TransportConfig,
    ControlNetworkConfig, WorkerCommand,
};
use crate::{
    session::{self, header, protocol, version},
    *,
};
use app_core::{CancellationToken, SessionLaunchRequest};
use std::{
    io::Read,
    sync::mpsc::{Receiver, SyncSender},
    time::{Duration, Instant},
};

const REMOTE_SWITCH_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_HEARTBEAT_INTERVAL: Duration = Duration::from_millis(4950);

#[derive(Clone, Copy, PartialEq, Eq)]
enum DataPort {
    Standalone,
    Waiting,
    Negotiating,
    Established,
}
impl DataPort {
    fn identity_deadline(self, config: &ControlNetworkConfig) -> Option<Instant> {
        let wait = match self {
            Self::Standalone => config.authentication_timeout,
            Self::Waiting => Duration::from_secs(10),
            Self::Negotiating => return None,
            Self::Established => Duration::from_secs(5),
        };
        Some(Instant::now() + wait)
    }
}

struct Publisher {
    host_id: String,
    clock: app_core::ClockRef,
    sender: SyncSender<ControlSessionExecutionResult>,
    ready: bool,
    data_port: DataPort,
}
impl Publisher {
    fn publish(
        &mut self,
        event: ControlSessionExecutionResult,
    ) -> Result<(), ControlProtocolError> {
        if matches!(event, ControlSessionExecutionResult::ControlReady { .. }) {
            self.ready = true;
        }
        self.sender
            .try_send(event)
            .map_err(|_| ControlProtocolError::Unavailable)
    }
    fn pin(&mut self, incorrect: bool) -> Result<(), ControlProtocolError> {
        self.ready = false;
        self.publish(ControlSessionExecutionResult::AwaitingLoginPin {
            host_id: self.host_id.clone(),
            at: self.clock.now_rfc3339(),
            message: if incorrect {
                "主机拒绝登录 PIN，请重新输入"
            } else {
                "主机请求登录 PIN"
            }
            .into(),
            pin_incorrect: incorrect,
            reported_rp_version: None,
            application_reason: None,
        })
    }
    fn feature(
        &mut self,
        event: ControlEvent,
        state: &ControlProtocolState,
    ) -> Result<(), ControlProtocolError> {
        self.publish(ControlSessionExecutionResult::ProtocolEvent {
            host_id: self.host_id.clone(),
            at: self.clock.now_rfc3339(),
            event,
            context: state.context().clone(),
        })
    }
}
pub(super) fn run(
    launch: SessionLaunchRequest,
    config: ControlNetworkConfig,
    transport: TransportConfig,
    options: ControlSessionOptions,
    clock: app_core::ClockRef,
    commands: Receiver<WorkerCommand>,
    events: SyncSender<ControlSessionExecutionResult>,
    token: CancellationToken,
) {
    let mut publisher = Publisher {
        host_id: launch.host_id.clone(),
        clock,
        sender: events,
        ready: false,
        data_port: if matches!(transport, TransportConfig::Remote { seed: Some(_), .. }) {
            DataPort::Waiting
        } else {
            DataPort::Standalone
        },
    };
    if let Err(error) = establish_and_run(
        &launch,
        &config,
        transport,
        options,
        &commands,
        &token,
        &mut publisher,
    ) {
        if token.is_cancelled() {
            return;
        }
        let (reported_rp_version, application_reason) = match &error {
            ControlProtocolError::Rejected {
                reported_rp_version,
                application_reason,
                ..
            } => (reported_rp_version.clone(), application_reason.clone()),
            _ => (None, None),
        };
        let event = if publisher.ready
            && matches!(
                error,
                ControlProtocolError::Network(_) | ControlProtocolError::Timeout
            ) {
            ControlSessionExecutionResult::Interrupted {
                host_id: publisher.host_id.clone(),
                at: publisher.clock.now_rfc3339(),
                message: error.to_string(),
                reported_rp_version,
                application_reason,
                interruption_reason: Some(error.to_string()),
                resume_attempt: 0,
                resume_attempt_limit: 3,
            }
        } else {
            ControlSessionExecutionResult::Failed {
                host_id: Some(publisher.host_id.clone()),
                at: publisher.clock.now_rfc3339(),
                message: error.to_string(),
                reported_rp_version,
                application_reason,
            }
        };
        let _ = publisher.publish(event);
    }
}
fn establish_and_run(
    launch: &SessionLaunchRequest,
    config: &ControlNetworkConfig,
    transport: TransportConfig,
    options: ControlSessionOptions,
    commands: &Receiver<WorkerCommand>,
    token: &CancellationToken,
    publisher: &mut Publisher,
) -> Result<(), ControlProtocolError> {
    let target = launch
        .target
        .as_ref()
        .ok_or(ControlProtocolError::Unavailable)?;
    let deadline = Instant::now() + config.connect_timeout;
    let mut factory = Factory::prepare(transport, launch, deadline, token)?;
    let (host, port) = factory.endpoint(&launch.host_address, target.session_port)?;
    let mut profile = target.profile;
    let mut nonce = None;
    for attempt in 0..2 {
        let built = build_session_request(&SessionRequestBuildInput {
            host: host.clone(),
            port,
            platform: profile.platform(),
            rp_regist_key: launch.credentials.rp_regist_key.clone(),
            rp_version: version(profile).into(),
        })?;
        let request = zeroize::Zeroizing::new(built.request_header_text);
        let response = factory.exchange_session(&host, port, &request, deadline, token)?;
        let envelope = parse_session_response_envelope_from_header_text(&response)?;
        if envelope.status_code == 200 {
            nonce = Some(
                decode_base64_nonce_fixed(
                    envelope
                        .rp_nonce
                        .as_deref()
                        .ok_or_else(|| protocol("会话缺少 RP-Nonce"))?,
                )
                .map_err(|message| protocol(&message))?,
            );
            break;
        }
        if attempt == 0
            && envelope
                .rp_application_reason
                .as_deref()
                .is_some_and(|reason| reason.eq_ignore_ascii_case("0x80108bff"))
        {
            let reported = envelope.rp_version.as_deref().unwrap_or_default();
            let retry = if profile.platform() == app_core::HostPlatform::Ps4 && reported == "5.0" {
                "9.0"
            } else {
                reported
            };
            if let Some(next) = session::profile_for_version(&profile.platform(), retry)
                .filter(|next| *next != profile)
            {
                profile = next;
                continue;
            }
        }
        return Err(ControlProtocolError::Rejected {
            status_code: envelope.status_code,
            application_reason: envelope.rp_application_reason,
            reported_rp_version: envelope.rp_version,
        });
    }
    let nonce = nonce.ok_or_else(|| protocol("会话版本协商缺少 nonce"))?;
    publisher.publish(ControlSessionExecutionResult::Authenticating {
        host_id: launch.host_id.clone(),
        at: publisher.clock.now_rfc3339(),
        message: "正在建立加密控制通道".into(),
    })?;
    let mut device_id = [0; 32];
    device_id[..10].copy_from_slice(&[0, 0x18, 0, 0, 0, 7, 0, 0x40, 0, 0x80]);
    getrandom::getrandom(&mut device_id[10..26]).map_err(|_| ControlProtocolError::Unavailable)?;
    let mut handshake = build_control_handshake(ControlHandshakeInput {
        host: &host,
        port,
        profile,
        regist_key: &launch.credentials.rp_regist_key,
        morning: &launch.credentials.rp_key,
        nonce,
        device_id,
        streaming_type: options.video_codec.streaming_type(),
    })?;
    // nonce 成功后给主机切换控制监听的时间，取消仍立即结束等待。
    if token
        .wait_cancelled(io::remaining(deadline, token)?.min(std::time::Duration::from_millis(10)))
    {
        return Err(ControlProtocolError::Cancelled);
    }
    io::remaining(deadline, token)?;
    let mut stream = factory.connect_control(&host, port, deadline, token)?;
    io::write(&mut stream, handshake.header.as_bytes(), deadline, token)?;
    let (response, tail) = io::read_header(&mut stream, deadline, token)?;
    let (status, headers) = session::parse_http_headers(&response)?;
    if status != 200 {
        return Err(ControlProtocolError::Rejected {
            status_code: status,
            application_reason: header(&headers, "rp-application-reason"),
            reported_rp_version: header(&headers, "rp-version"),
        });
    }
    let server_type = header(&headers, "rp-server-type")
        .map(|encoded| handshake.codec.server_type(&encoded))
        .transpose()?;
    let prohibited = header(&headers, "rp-prohibit").as_deref() == Some("1");
    if stream.is_remote() {
        handshake.codec.complete_remote_handshake(profile)?;
    }
    stream.accept_header(deadline)?;
    let mut decoder = ControlFrameDecoder::default();
    decoder.push(&tail)?;
    let mut state = ControlProtocolState::new(profile, options, server_type, prohibited);
    state.set_network_context(nonce, stream.peer_addr()?);
    control_loop(
        &mut stream,
        &mut handshake.codec,
        &mut decoder,
        config,
        commands,
        token,
        publisher,
        state,
    )
}

fn control_loop(
    stream: &mut ControlStream,
    codec: &mut ControlFrameCodec,
    decoder: &mut ControlFrameDecoder,
    config: &ControlNetworkConfig,
    commands: &Receiver<WorkerCommand>,
    token: &CancellationToken,
    publisher: &mut Publisher,
    mut state: ControlProtocolState,
) -> Result<(), ControlProtocolError> {
    let mut waiting_pin = false;
    let mut pin_submitted = false;
    let mut auth_deadline = publisher.data_port.identity_deadline(config);
    let mut partial_since = None;
    let mut last_activity = Instant::now();
    let mut switch_deadline = None;
    let mut next_heartbeat = None;
    let mut chunk = [0; 4096];
    loop {
        io::remaining(Instant::now() + config.write_timeout, token)?;
        if let ControlStream::Rudp(s) = &mut *stream {
            if s.take_ack_progress() {
                last_activity = Instant::now();
            }
        }
        while let Some(event) = stream.take_event() {
            if let psengine_remote::rudp::Event::Unknown(packet) = event {
                let kind = packet.kind.number();
                let message = format!(
                    "远程控制扩展报文 flags=0x{:x} len={}",
                    packet.flags,
                    packet.body.len()
                );
                publisher.feature(ControlEvent::ProtocolWarning { kind, message }, &state)?;
            }
        }
        if last_activity.elapsed() >= config.idle_timeout {
            return Err(ControlProtocolError::Timeout);
        }
        while let Some(frame) = decoder.next_frame()? {
            partial_since = None;
            let payload = codec.decrypt(&frame.payload)?;
            if let (0x34, ControlStream::Rudp(s)) = (frame.kind, &mut *stream) {
                if switch_deadline.take().is_none() {
                    continue;
                }
                s.confirm_switch_delivery().map_err(io::remote_error)?;
            }
            match frame.kind {
                0x00fe => {
                    reply_heartbeat(stream, codec, config, token)?;
                    if stream.is_remote() {
                        next_heartbeat = Some(Instant::now() + REMOTE_HEARTBEAT_INTERVAL);
                    }
                }
                0x0004 => {
                    if publisher.ready {
                        return Err(protocol("主机在控制就绪后重新请求认证"));
                    }
                    waiting_pin = true;
                    pin_submitted = false;
                    auth_deadline = None;
                    publisher.pin(false)?;
                }
                0x0005 => {
                    if payload.is_empty() {
                        return Err(protocol("登录状态需要1字节"));
                    }
                    match payload[0] {
                        0 => {
                            waiting_pin = false;
                            pin_submitted = false;
                            auth_deadline = if publisher.ready {
                                None
                            } else {
                                publisher.data_port.identity_deadline(config)
                            };
                        }
                        1 if waiting_pin || pin_submitted => {
                            waiting_pin = true;
                            pin_submitted = false;
                            auth_deadline = None;
                            publisher.pin(true)?;
                        }
                        1 => {}
                        _ => return Err(protocol("主机登录状态拒绝")),
                    }
                }
                0x0033 => {
                    if state.context().identity.is_none() {
                        let identity = match features::host_identity(&payload) {
                            Ok(identity) => identity,
                            Err(_) if state.context().options.session_id_fallback => {
                                features::fallback_identity()?
                            }
                            Err(error) => return Err(error),
                        };
                        state.set_identity(identity);
                    }
                }
                _ => match state.receive(frame.kind, &payload) {
                    Ok(Some(event)) => publisher.feature(event, &state)?,
                    Ok(None) => {}
                    Err(error) => publisher.feature(
                        ControlEvent::ProtocolWarning {
                            kind: frame.kind,
                            message: error.to_string(),
                        },
                        &state,
                    )?,
                },
            }
        }
        if auth_deadline.is_some_and(|deadline| Instant::now() >= deadline) && !publisher.ready {
            if waiting_pin || pin_submitted || decoder.has_partial_frame() {
                return Err(ControlProtocolError::Timeout);
            }
            auth_deadline = None;
            if state.context().identity.is_none() {
                if publisher.data_port == DataPort::Waiting {
                    // 主机可能等数据端口打通后才给 ID。此时只协商端口，媒体继续等待认证。
                    publisher.data_port = DataPort::Negotiating;
                    publisher.feature(ControlEvent::RemoteDataPortRequested, &state)?;
                } else if state.context().options.session_id_fallback {
                    state.set_identity(features::fallback_identity()?);
                } else {
                    return Err(ControlProtocolError::Timeout);
                }
            }
        }
        if switch_deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(ControlProtocolError::Network(
                "等待主机控制切换确认 0x0034 超时".into(),
            ));
        }
        if next_heartbeat.is_some_and(|end| Instant::now() >= end) {
            reply_heartbeat(stream, codec, config, token)?;
            next_heartbeat = Some(Instant::now() + REMOTE_HEARTBEAT_INTERVAL);
        }
        if !publisher.ready && !waiting_pin && !pin_submitted {
            if let Some(identity) = &state.context().identity {
                let session_id = identity.value.clone();
                // 功能序列共享握手之后的发送计数，完成发送后交付控制上下文。
                write_messages(stream, codec, state.initial_messages(), config, token)?;
                auth_deadline = None;
                publisher.publish(ControlSessionExecutionResult::ControlReady {
                    host_id: publisher.host_id.clone(),
                    at: publisher.clock.now_rfc3339(),
                    message: "控制通道已认证，等待媒体建连".into(),
                    session_id,
                    server_type: state.context().server_type,
                    prohibited: state.context().display_prohibited,
                    context: state.context().clone(),
                })?;
            }
        }
        for _ in 0..16 {
            let Ok(command) = commands.try_recv() else {
                break;
            };
            match command {
                WorkerCommand::Pin(pin) => {
                    if !waiting_pin {
                        return Err(ControlProtocolError::InvalidPhase(
                            "主机已结束 PIN 请求".into(),
                        ));
                    }
                    io::write(
                        stream,
                        &codec.encode_login_pin(pin.as_bytes())?,
                        Instant::now() + config.write_timeout,
                        token,
                    )?;
                    waiting_pin = false;
                    pin_submitted = true;
                    auth_deadline = Some(Instant::now() + config.authentication_timeout);
                }
                WorkerCommand::RemoteSwitch => {
                    stream.request_switch(Instant::now() + config.write_timeout)?;
                    switch_deadline = Some(Instant::now() + REMOTE_SWITCH_TIMEOUT);
                }
                WorkerCommand::RemoteDataReady => {
                    publisher.data_port = DataPort::Established;
                    if !publisher.ready && !waiting_pin && !pin_submitted {
                        auth_deadline = publisher.data_port.identity_deadline(config);
                    }
                }
                WorkerCommand::Control(command) => match state.command(&command) {
                    Ok((messages, event)) => {
                        write_messages(stream, codec, messages, config, token)?;
                        publisher.feature(event, &state)?;
                    }
                    Err(error) => publisher.feature(
                        ControlEvent::CommandRejected {
                            command,
                            message: error.to_string(),
                        },
                        &state,
                    )?,
                },
            }
        }
        if decoder.has_partial_frame() {
            let since = partial_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= config.frame_timeout {
                return Err(protocol("控制帧接收截断或超时"));
            }
        } else {
            partial_since = None;
        }
        match stream.read(&mut chunk) {
            Ok(0) if decoder.has_partial_frame() => return Err(protocol("控制帧截断")),
            Ok(0) => return Err(ControlProtocolError::Network("主机关闭控制连接".into())),
            Ok(count) => {
                last_activity = Instant::now();
                decoder.push(&chunk[..count])?;
            }
            Err(e) if io::retryable(&e) => {}
            Err(e) => return Err(io::network(e)),
        }
    }
}

fn reply_heartbeat(
    stream: &mut ControlStream,
    codec: &mut ControlFrameCodec,
    config: &ControlNetworkConfig,
    token: &CancellationToken,
) -> Result<(), ControlProtocolError> {
    io::write(
        stream,
        &codec.encode(0x01fe, &[])?,
        Instant::now() + config.write_timeout,
        token,
    )
}

fn write_messages(
    stream: &mut ControlStream,
    codec: &mut ControlFrameCodec,
    messages: Vec<ControlMessage>,
    config: &ControlNetworkConfig,
    token: &CancellationToken,
) -> Result<(), ControlProtocolError> {
    let deadline = Instant::now() + config.write_timeout;
    for message in messages {
        io::write(
            stream,
            &codec.encode(message.kind, &message.payload)?,
            deadline,
            token,
        )?;
    }
    Ok(())
}
