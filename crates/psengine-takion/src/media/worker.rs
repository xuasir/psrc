//! 主机探测、媒体连接与事件循环，依据 docs/protocol/senkusha.md。
use super::{engine::*, *};
use crate::{input::InputScheduler, microphone::MicrophoneSender};
use crate::{senkusha, ConnectionConfig};
use app_core::CancellationToken;
use std::{
    net::UdpSocket,
    sync::{
        mpsc::{Receiver, SyncSender},
        Arc, Mutex,
    },
};
pub(super) fn run(
    request: MediaStartRequest,
    remote_socket: Option<UdpSocket>,
    config: MediaNetworkConfig,
    cancel: CancellationToken,
    commands: Receiver<WorkerCommand>,
    events: SyncSender<MediaEngineEvent>,
    packets: Arc<Mutex<PacketQueue>>,
) {
    let host_id = request.host_id.clone();
    let result = execute(
        request,
        remote_socket,
        &config,
        &cancel,
        &commands,
        &events,
        &packets,
    );
    // 终结事件发布前回收媒体，诊断和可靠控制保留给领域层消费。
    packets
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .discard_media();
    let event = match result {
        Ok(reason) => MediaEngineEvent::Stopped { host_id, reason },
        Err(TakionError::Cancelled) => MediaEngineEvent::Stopped {
            host_id,
            reason: "媒体已取消".into(),
        },
        Err(e) => MediaEngineEvent::Failed {
            host_id,
            reason: e.to_string(),
        },
    };
    let _ = events.try_send(event);
}
fn execute(
    request: MediaStartRequest,
    remote_socket: Option<UdpSocket>,
    config: &MediaNetworkConfig,
    cancel: &CancellationToken,
    commands: &Receiver<WorkerCommand>,
    events: &SyncSender<MediaEngineEvent>,
    packets: &Arc<Mutex<PacketQueue>>,
) -> Result<String> {
    let deadline = Instant::now() + config.start_timeout;
    let host_id = request.host_id.clone();
    publish(
        events,
        MediaEngineEvent::Preparing {
            host_id: host_id.clone(),
        },
    )?;
    let mut peer = request.peer;
    let probe_socket = if let Some(socket) = &remote_socket {
        // 两个句柄共享同一 kernel socket，探测和媒体依次接收。
        socket.try_clone()?
    } else {
        peer.set_port(config.probe_port);
        socket(peer, cancel)?
    };
    let mut probe_config = config.probe.clone();
    probe_config.total_timeout = probe_config.total_timeout.min(remaining(deadline, cancel)?);
    probe_config.phase_timeout = probe_config.phase_timeout.min(probe_config.total_timeout);
    let result = senkusha::probe(
        probe_socket,
        bounded_config(&config.connection, deadline, cancel)?,
        probe_config,
        cancel.clone(),
    )?;
    let mut options = request.options;
    options.mtu_in = result.mtu_in;
    options.mtu_out = result.mtu_out;
    options.rtt = result.rtt;
    publish(
        events,
        MediaEngineEvent::Probed {
            host_id: host_id.clone(),
            result,
        },
    )?;
    let media_socket = if let Some(socket) = remote_socket {
        wait_remote_activation(commands, deadline, cancel)?;
        socket
    } else {
        peer.set_port(config.media_port);
        socket(peer, cancel)?
    };
    let connection = TakionConnection::connect(
        media_socket,
        options.version,
        bounded_config(&config.connection, deadline, cancel)?,
        cancel.clone(),
    )?;
    let cipher = SessionCipher::new(request.family, request.nonce, *request.morning);
    let mut session = MediaSession::start(
        connection,
        &options,
        &request.session_id,
        &cipher,
        config.peer_key_policy,
        config.runtime.clone(),
        deadline,
    )?;
    packets.lock().unwrap_or_else(|e| e.into_inner()).drops = session.early_dropped_packets();
    let mut pipeline = StreamPipeline::new(
        config.pipeline.clone(),
        options.codec,
        session.stream_info(),
        Instant::now(),
    )?;
    session.request_idr()?;
    let mut input = InputScheduler::new(options.version, 32)?;
    let mut microphone = MicrophoneSender::default();
    publish(
        events,
        MediaEngineEvent::Ready {
            host_id,
            info: session.stream_info().clone(),
        },
    )?;
    loop {
        if cancel.is_cancelled() {
            return Err(TakionError::Cancelled);
        }
        for _ in 0..32 {
            match commands.try_recv() {
                Ok(WorkerCommand::Media(MediaCommand::Input(state))) => {
                    input.update(state)?;
                    send_input(&mut session, &mut input)?;
                }
                Ok(WorkerCommand::Media(MediaCommand::Microphone(unit))) => {
                    if let Some(packet) = microphone.prepare(unit) {
                        session.send_microphone(&packet)?;
                        microphone.commit(&packet)?;
                    }
                }
                Ok(WorkerCommand::Media(MediaCommand::ResetMicrophone)) => microphone.reset(),
                Ok(WorkerCommand::Media(MediaCommand::DecoderRejected { frame })) => {
                    packets
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .discard_video();
                    let output = pipeline.decoder_rejected(frame, Instant::now());
                    output_events(&mut session, &mut pipeline, output, packets, config)?;
                }
                Ok(WorkerCommand::Media(MediaCommand::Message { channel, message })) => {
                    session.send_message(channel, message)?
                }
                Ok(WorkerCommand::Media(MediaCommand::Feedback {
                    state,
                    sequence,
                    payload,
                })) => session.send_feedback(state, sequence, &payload)?,
                Ok(WorkerCommand::Media(MediaCommand::Congestion(c))) => {
                    session.send_congestion(c)?
                }
                Ok(WorkerCommand::Media(MediaCommand::Disconnect)) => {
                    return match session.disconnect(Instant::now() + Duration::from_millis(250)) {
                        Ok(()) => Ok("媒体已断开".into()),
                        // 主动退出在确认期限到达后完成本地停止。
                        Err(TakionError::Timeout(_) | TakionError::RetransmissionExhausted(_)) => {
                            Ok("媒体已断开，主机确认超时".into())
                        }
                        Err(error) => Err(error),
                    };
                }
                Ok(WorkerCommand::ActivateRemote) => {
                    return Err(TakionError::InvalidPhase("媒体已激活"))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Ok("媒体命令入口已关闭".into())
                }
            }
        }
        send_input(&mut session, &mut input)?;
        // 有界批次先消费内核及握手队列；真正读空后才判定缺片超时。
        let batch_deadline = Instant::now() + Duration::from_millis(4);
        let mut drained = false;
        for _ in 0..256 {
            match session.next_event(batch_deadline) {
                Ok(MediaEvent::Disconnected(reason)) => return Ok(reason),
                Ok(event) => {
                    let output = match pipeline.ingest(event, Instant::now()) {
                        Ok(output) => output,
                        Err(e) => vec![MediaEvent::ProtocolError(e.to_string())],
                    };
                    output_events(&mut session, &mut pipeline, output, packets, config)?;
                }
                Err(TakionError::Timeout("媒体事件")) => {
                    drained = true;
                    break;
                }
                Err(e) => return Err(e),
            }
            if Instant::now() >= batch_deadline {
                break;
            }
        }
        // 握手 ACK 等待可能积累同帧分片；交付完缓存再按墙钟判断缺包。
        if drained && !session.has_buffered_events() {
            let output = pipeline.tick(Instant::now());
            output_events(&mut session, &mut pipeline, output, packets, config)?;
        }
    }
}
fn wait_remote_activation(
    commands: &Receiver<WorkerCommand>,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<()> {
    loop {
        let wait = remaining(deadline, cancel)?.min(Duration::from_millis(10));
        match commands.recv_timeout(wait) {
            Ok(WorkerCommand::ActivateRemote) => return Ok(()),
            Ok(WorkerCommand::Media(_)) => {
                return Err(TakionError::InvalidPhase("等待远程切换 ACK"))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(TakionError::Cancelled)
            }
        }
    }
}
fn send_input(session: &mut MediaSession, input: &mut InputScheduler) -> Result<()> {
    for _ in 0..64 {
        let now = Instant::now();
        let Some(packet) = input.next(now)? else {
            break;
        };
        session.send_feedback(packet.state, packet.sequence, &packet.payload)?;
        input.commit(&packet, now)?;
    }
    Ok(())
}
fn output_events(
    session: &mut MediaSession,
    pipeline: &mut StreamPipeline,
    output: Vec<MediaEvent>,
    packets: &Arc<Mutex<PacketQueue>>,
    config: &MediaNetworkConfig,
) -> Result<()> {
    let mut overflow = false;
    for event in output {
        if overflow && matches!(event, MediaEvent::Encoded(StreamEvent::Video(_))) {
            let mut q = packets.lock().unwrap_or_else(|e| e.into_inner());
            q.drops = q.drops.saturating_add(1);
            continue;
        }
        match &event {
            MediaEvent::Encoded(StreamEvent::RequestIdr) => session.request_idr()?,
            MediaEvent::Encoded(StreamEvent::VideoLost(range)) => {
                session.report_corrupt(range.start, range.end)?
            }
            MediaEvent::Network(report) => session.send_congestion(Congestion {
                word: 0,
                received: report.reported_received,
                lost: report.reported_lost,
            })?,
            _ => {}
        }
        let dropped = packets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event, config)?;
        if let Some(frame) = dropped {
            overflow = true;
            for recovery in pipeline.decoder_rejected(frame, Instant::now()) {
                match &recovery {
                    MediaEvent::Encoded(StreamEvent::RequestIdr) => session.request_idr()?,
                    MediaEvent::Encoded(StreamEvent::VideoLost(r)) => {
                        session.report_corrupt(r.start, r.end)?
                    }
                    _ => {}
                }
                if !matches!(recovery, MediaEvent::Encoded(StreamEvent::Video(_))) {
                    packets
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(recovery, config)?;
                }
            }
        }
    }
    Ok(())
}
fn publish(events: &SyncSender<MediaEngineEvent>, event: MediaEngineEvent) -> Result<()> {
    events
        .try_send(event)
        .map_err(|_| TakionError::Backpressure)
}
fn socket(peer: std::net::SocketAddr, cancel: &CancellationToken) -> Result<UdpSocket> {
    if cancel.is_cancelled() {
        return Err(TakionError::Cancelled);
    }
    let socket = UdpSocket::bind(if peer.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    })?;
    socket.connect(peer)?;
    Ok(socket)
}
fn remaining(deadline: Instant, cancel: &CancellationToken) -> Result<Duration> {
    if cancel.is_cancelled() {
        return Err(TakionError::Cancelled);
    }
    let d = deadline.saturating_duration_since(Instant::now());
    if d.is_zero() {
        return Err(TakionError::Timeout("媒体启动总截止时间"));
    }
    Ok(d)
}
fn bounded_config(
    config: &ConnectionConfig,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<ConnectionConfig> {
    let mut config = config.clone();
    config.handshake_timeout = config.handshake_timeout.min(remaining(deadline, cancel)?);
    config.handshake_retry = config.handshake_retry.min(config.handshake_timeout);
    Ok(config)
}
