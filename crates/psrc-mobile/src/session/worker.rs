//! 会话线程统一推进控制、媒体与恢复，平台线程按租约消费编码输出。
use super::{credentials::*, model::*, packets::*, Command, Session};
use app_core::SessionPhase;
use psengine_ctrl::{ControlCommand, ControlEvent};
use psengine_stream::Codec;
use psengine_takion::protocol::Message;
use psengine_takion::senkusha::ProbeStatus;
use psrc_media::stream::{MediaMode, MediaPacketizer};
use serde_json::{json, Value};
use std::{
    sync::{atomic::Ordering, mpsc::Receiver, Arc, Mutex},
    time::{Duration, Instant},
};

type Domain = app_session::SessionService<MobileAdapter>;
pub(super) fn run(
    mut config: SessionConfig,
    session: &Arc<Session>,
    commands: Receiver<Command>,
) -> Result<(), String> {
    let host = Arc::new(Mutex::new(config.host()));
    let sink = MobileCredentialSink {
        host: host.clone(),
        session: Arc::downgrade(session),
    };
    let mut domain = Domain::new_with_dependencies(
        MobileAdapter(host),
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
        Box::new(sink),
    )
    .with_media_engine(Box::new(
        psengine_takion::media::LanMediaEngine::with_config(config.network_config()),
    ));
    domain
        .configure_control(config.control_options())
        .map_err(|e| e.to_string())?;
    domain
        .configure_media(config.video_options())
        .map_err(|e| e.to_string())?;
    if let Some(remote) = &mut config.remote {
        let account = crate::remote::account(&remote.account_id)?;
        let authorization = Arc::new(MobileAuthorization::new(
            account,
            std::mem::take(&mut remote.access_token),
            Arc::downgrade(session),
        )?);
        *session
            .authorization
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(authorization.clone());
        let runtime = crate::remote::runtime();
        let _runtime_context = runtime.enter();
        let client = Arc::new(
            psengine_remote::signaling::PsnClient::new(
                account,
                authorization,
                psengine_remote::signaling::Endpoints::default(),
            )
            .map_err(|e| e.to_string())?,
        );
        client
            .attach_creation_store(Arc::new(
                psengine_remote::signaling::FileCreationStore::open(
                    std::path::PathBuf::from(&remote.storage_directory),
                    account,
                )
                .map_err(|e| e.to_string())?,
            ))
            .map_err(|e| e.to_string())?;
        domain
            .configure_remote(
                app_session::remote::RemoteConnector::new(
                    runtime.handle().clone(),
                    client,
                    crate::remote::network_config(),
                )?
                .with_log_context(crate::logging::Scope::current().remote()),
            )
            .map_err(|e| e.to_string())?;
    }
    let result = drive(&config, session, commands, &mut domain);
    // 关闭可发生在实时唤醒等待中，取消后沿正常释放路径结束工作线程。
    let result = if session.token.is_cancelled() {
        Ok(())
    } else {
        result
    };
    if session.sleep_on_stop.load(Ordering::Acquire) && domain.snapshot().control_ready {
        if domain.send_control(ControlCommand::Standby).is_ok() {
            let deadline = Instant::now() + Duration::from_millis(350);
            while Instant::now() < deadline {
                let _ = domain.poll_control_signal();
                if domain
                    .drain_control_events()
                    .iter()
                    .any(|e| matches!(e.event, ControlEvent::StandbySubmitted))
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
    }
    domain.disconnect();
    let cleanup = domain.take_remote_cleanup();
    drop(domain);
    session.packets.discard_media();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut cleanup_result = Ok(());
    for pending in cleanup {
        if let Err(error) = pending.wait(deadline.saturating_duration_since(Instant::now())) {
            cleanup_result = Err(error);
        }
    }
    result.and(cleanup_result)
}
fn connect(
    config: &SessionConfig,
    domain: &mut Domain,
    session: &Session,
    generation: u64,
) -> Result<(), String> {
    super::direct::prepare(config, session, generation)?;
    if let Some(remote) = &config.remote {
        let device = remote
            .device
            .as_deref()
            .map(crate::remote::device)
            .transpose()?;
        domain
            .connect_remote(config.host_id.clone(), device)
            .map_err(|e| e.to_string())?;
    } else {
        domain
            .connect(config.host_id.clone())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn resume(
    config: &SessionConfig,
    session: &Session,
    generation: u64,
    domain: &mut Domain,
) -> Result<(), app_session::SessionError> {
    super::direct::prepare(config, session, generation)
        .map_err(app_session::SessionError::InvalidOperation)?;
    let snapshot = domain.snapshot();
    // 初次登录失败保留原配置，手动重试重新建立连接；中断恢复继续原预算。
    if config.remote.is_none()
        && snapshot.phase == SessionPhase::Error
        && !snapshot.recovery.interrupted
    {
        domain.disconnect();
        domain.connect(config.host_id.clone()).map(|_| ())
    } else {
        domain.resume().map(|_| ())
    }
}
fn drive(
    config: &SessionConfig,
    session: &Arc<Session>,
    commands: Receiver<Command>,
    domain: &mut Domain,
) -> Result<(), String> {
    if session.token.is_cancelled() {
        return Ok(());
    }
    connect(config, domain, session, 1)?;
    let mut generation = 1;
    let mut packets = MediaPacketizer::new(
        match config.video.codec.as_str() {
            "hevc" => Codec::Hevc,
            "hevcHdr" => Codec::HevcHdr,
            _ => Codec::H264,
        },
        config.video.fps,
        match config.av_mode.as_str() {
            "audioOnly" => MediaMode::AudioOnly,
            "videoOnly" => MediaMode::VideoOnly,
            _ => MediaMode::AudioAndVideo,
        },
    );
    let mut bitrate_kbps = 0.;
    let mut window_bytes = 0;
    let mut last_status = Value::Null;
    let mut next_status = Instant::now();
    let mut bitrate_window = Instant::now();
    let mut paused = false;
    let mut microphone_muted = true;
    let mut microphone_setup = false;
    let mut microphone = super::audio::Microphone::new(config.audio);
    let mut microphone_revision = session.microphone_revision.load(Ordering::Acquire);
    let mut retry_attempts = 0u32;
    let mut retry_at: Option<Instant> = None;
    while !session.token.is_cancelled() && !session.stopping.load(Ordering::Acquire) {
        recover_queue_video(session, generation, domain)?;
        let mut begin_generation = false;
        for _ in 0..64 {
            let command = match commands.try_recv() {
                Ok(command) => command,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(()),
            };
            let result = match command {
                Command::Pin(pin) => domain.submit_control_login_pin(pin).map(|_| ()),
                Command::Resume => {
                    super::input::reset(session);
                    begin_generation = true;
                    retry_at = None;
                    if !domain.snapshot().recovery.interrupted {
                        retry_attempts = 0;
                    }
                    // 先切换输出代次，再发送实时准备事件，保证唤醒阶段随重试交付。
                    generation = advance(session);
                    if paused {
                        paused = false;
                        connect(config, domain, session, generation)
                            .map_err(app_session::SessionError::InvalidOperation)
                    } else {
                        resume(config, session, generation, domain)
                    }
                }
                Command::Pause => {
                    super::input::reset(session);
                    domain.disconnect();
                    paused = true;
                    microphone_muted = true;
                    microphone_setup = false;
                    microphone.reset();
                    session.packets.discard_media();
                    retry_at = None;
                    Ok(())
                }
                Command::VideoStalled(reported_generation) => {
                    if reported_generation == generation
                        && !paused
                        && domain.snapshot().control_ready
                    {
                        domain
                            .report_transport_interruption("媒体呈现持续停滞超过 10 秒".into())
                            .map(|_| ())
                    } else {
                        Ok(())
                    }
                }
                Command::MicrophoneMuted {
                    generation: source_generation,
                    muted,
                } => {
                    if source_generation != generation {
                        continue;
                    }
                    microphone_muted = muted;
                    let _ = domain.reset_microphone_history();
                    microphone.reset();
                    if domain.snapshot().control_ready {
                        (|| {
                            if !microphone_setup {
                                domain.send_control(ControlCommand::ConnectMicrophone)?;
                                microphone_setup = true;
                            }
                            domain
                                .send_control(ControlCommand::SetMicrophoneMuted(muted))
                                .map(|_| ())
                        })()
                    } else {
                        Ok(())
                    }
                }
                Command::AudioSettings(settings) => {
                    microphone.configure(settings);
                    let _ = domain.reset_microphone_history();
                    Ok(())
                }
                Command::MicrophoneReset {
                    generation: source_generation,
                } => {
                    if source_generation == generation {
                        microphone.reset();
                        let _ = domain.reset_microphone_history();
                    }
                    Ok(())
                }
                Command::MicrophonePcm {
                    generation: source_generation,
                    revision,
                    pcm,
                    at,
                } => {
                    if !paused
                        && !microphone_muted
                        && microphone_setup
                        && source_generation == generation
                        && revision == session.microphone_revision.load(Ordering::Acquire)
                    {
                        // 采集复位命令遇到队列背压时，首个新修订帧仍清除旧源历史。
                        if microphone_revision != revision {
                            microphone_revision = revision;
                            microphone.reset();
                            let _ = domain.reset_microphone_history();
                        }
                        microphone
                            .encode(&pcm, at)
                            .map_err(app_session::SessionError::InvalidOperation)
                            .and_then(|unit| domain.send_encoded_microphone(unit))
                    } else {
                        Ok(())
                    }
                }
                Command::DecoderRejected {
                    frame,
                    generation: source_generation,
                } => {
                    if source_generation == generation {
                        session.packets.discard_video();
                        domain.report_video_decode_rejection(frame)
                    } else {
                        Ok(())
                    }
                }
                Command::Idr => {
                    domain.send_media_command(psengine_takion::media::MediaCommand::Message {
                        channel: 2,
                        message: Message::IdrRequest,
                    })
                }
                Command::Home => domain.send_control(ControlCommand::GoHome).map(|_| ()),
                Command::KeyboardText(text) => domain
                    .send_control(ControlCommand::SetKeyboardText(text))
                    .map(|_| ()),
                Command::KeyboardClose(accept) => domain
                    .send_control(ControlCommand::CloseKeyboard { accept })
                    .map(|_| ()),
            };
            if let Err(error) = result {
                event(session, generation, "commandFailed", &error.to_string())?;
            }
        }
        if begin_generation {
            packets.reset();
            microphone_muted = true;
            microphone_setup = false;
            microphone.reset();
            last_status = Value::Null;
        }
        if !paused {
            if let Err(error) = domain
                .poll_control_signal()
                .and_then(|_| domain.poll_media_signal())
            {
                let _ = domain.report_transport_interruption(error.to_string());
                event(session, generation, "protocolFailure", &error.to_string())?;
            }
            let snapshot = domain.snapshot();
            if snapshot.phase == SessionPhase::Streaming
                && domain.pending_console_login_pin().is_none()
            {
                session.input_ready.store(true, Ordering::Release);
                for _ in 0..16 {
                    let state = session
                        .input
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .next(Instant::now());
                    let Some(state) = state else {
                        break;
                    };
                    if domain.update_input(state.clone()).is_err() {
                        session
                            .input
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .retry(state);
                        break;
                    }
                }
            } else {
                super::input::reset(session);
            }
            if snapshot.phase == SessionPhase::Error
                && snapshot.recovery.interrupted
                && retry_attempts < 3
            {
                let at = retry_at.get_or_insert_with(|| {
                    Instant::now() + Duration::from_secs(1 << retry_attempts)
                });
                if Instant::now() >= *at {
                    retry_attempts += 1;
                    retry_at = None;
                    generation = advance(session);
                    packets.reset();
                    microphone_muted = true;
                    microphone_setup = false;
                    microphone.reset();
                    if let Err(error) = resume(config, session, generation, domain) {
                        event(session, generation, "recoveryFailed", &error.to_string())?;
                    }
                }
            } else if snapshot.phase == SessionPhase::Streaming {
                retry_attempts = 0;
                retry_at = None;
            }
            if domain.snapshot().control_ready && !microphone_setup {
                domain
                    .send_control(ControlCommand::ConnectMicrophone)
                    .map_err(|e| e.to_string())?;
                domain
                    .send_control(ControlCommand::SetMicrophoneMuted(microphone_muted))
                    .map_err(|e| e.to_string())?;
                microphone_setup = true;
            }
            if let Some(info) = domain.media_stream_info() {
                for packet in packets.configure(info, generation)? {
                    microphone.playback(&packet, !microphone_muted)?;
                    session.packets.push(packet)?;
                }
            }
            for event in domain.drain_control_events() {
                control_event(session, generation, event.event)?;
            }
            // 初始 Ready 通过独立事件队列到达，配置就绪后再消费编码包。
            if domain.media_stream_info().is_some() {
                for event in domain.drain_media_packets(128) {
                    for packet in packets.consume(event, generation)? {
                        microphone.playback(&packet, !microphone_muted)?;
                        session.packets.push(packet)?;
                    }
                }
            }
        }
        recover_queue_video(session, generation, domain)?;
        let now = Instant::now();
        if now.duration_since(bitrate_window) >= Duration::from_secs(1) {
            bitrate_kbps = (packets.counters.video_bytes - window_bytes) as f64 * 8.
                / now.duration_since(bitrate_window).as_secs_f64()
                / 1000.;
            window_bytes = packets.counters.video_bytes;
            bitrate_window = now;
        }
        let probe = domain.media_probe_result();
        let probe_status = probe.map(|p| match p.status {
            ProbeStatus::Measured => "measured",
            ProbeStatus::Partial { .. } => "partial",
            ProbeStatus::Fallback { .. } => "fallback",
        });
        // 协议的回退 RTT 只用于建链，展示与日志只接收有回包的测量值。
        let measured_rtt =
            probe.filter(|p| p.samples > 0 && !matches!(p.status, ProbeStatus::Fallback { .. }));
        let status = json!({"session":session.id,"snapshot":domain.snapshot(),"loginPinRequested":domain.pending_console_login_pin(),"paused":paused,
            "displayProhibited":domain.control_context().is_some_and(|c|c.display_prohibited),"route":if config.remote.is_some(){"psn"}else{"direct"},
            "rttMs":measured_rtt.map(|p|p.rtt.as_secs_f64()*1000.),"rttSource":"senkusha","probeStatus":probe_status,"probeSamples":probe.map(|p|p.samples),
            "bitrateKbps":bitrate_kbps,"videoBytes":packets.counters.video_bytes,"videoFrames":packets.counters.video_frames,
            "receivedPackets":packets.counters.received,"lostPackets":packets.counters.lost,"recoveredUnits":packets.counters.recovered,"lostFrames":packets.counters.lost_frames,
            "idrRequests":packets.counters.idr_requests,"assemblyFailures":packets.counters.assembly_failures,
            "referenceFailures":packets.counters.reference_failures,"bitstreamFailures":packets.counters.bitstream_failures,
            "queueDropped":session.packets.dropped(),"protocolDropped":domain.media_dropped_packets(),"clockNs":now_ns()});
        let phase_changed = status["snapshot"]["phase"] != last_status["snapshot"]["phase"]
            || status["loginPinRequested"] != last_status["loginPinRequested"]
            || status["paused"] != last_status["paused"]
            || status["displayProhibited"] != last_status["displayProhibited"];
        if phase_changed || now >= next_status {
            session
                .packets
                .push(Packet::new(STATUS, generation, status.clone(), Vec::new()))?;
            last_status = status;
            next_status = now + Duration::from_millis(250);
        }
        session.token.wait_cancelled(Duration::from_millis(2));
    }
    Ok(())
}
fn recover_queue_video(
    session: &Session,
    generation: u64,
    domain: &mut Domain,
) -> Result<(), String> {
    if let Some(frame) = session.packets.take_video_rejection(generation) {
        domain
            .report_video_decode_rejection(frame)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn advance(session: &Session) -> u64 {
    super::input::reset(session);
    session.microphone_revision.fetch_add(1, Ordering::AcqRel);
    session.packets.next_generation();
    session.generation.fetch_add(1, Ordering::AcqRel) + 1
}
pub(super) fn event(
    session: &Session,
    generation: u64,
    name: &str,
    message: &str,
) -> Result<(), String> {
    session
        .packets
        .push(Packet::new(
            EVENT,
            generation,
            json!({"event":name,"message":message}),
            Vec::new(),
        ))
        .map(|_| ())
}
fn control_event(session: &Session, generation: u64, event: ControlEvent) -> Result<(), String> {
    let metadata = match event {
        ControlEvent::KeyboardOpened { text } => json!({"event":"keyboardOpened","text":text}),
        ControlEvent::KeyboardTextChanged { text, counter } => {
            json!({"event":"keyboardChanged","text":text,"counter":counter})
        }
        ControlEvent::KeyboardClosed => json!({"event":"keyboardClosed"}),
        ControlEvent::DisplayProhibited(prohibited) => {
            json!({"event":"displayProhibited","prohibited":prohibited})
        }
        ControlEvent::MicrophoneMuted(muted) => json!({"event":"microphoneMuted","muted":muted}),
        ControlEvent::CommandRejected { message, .. }
        | ControlEvent::ProtocolWarning { message, .. } => {
            json!({"event":"controlWarning","message":message})
        }
        _ => return Ok(()),
    };
    session
        .packets
        .push(Packet::new(EVENT, generation, metadata, Vec::new()))
        .map(|_| ())
}
