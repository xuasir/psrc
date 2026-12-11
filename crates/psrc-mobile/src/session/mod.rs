//! 正式移动串流宿主：共享领域装配、专用工作线程与媒体租约。
mod audio;
mod credentials;
mod direct;
mod input;
mod model;
mod packets;
mod worker;
use credentials::MobileAuthorization;
pub use input::{
    psrc_mobile_controller_config, psrc_mobile_controller_input,
    psrc_mobile_controller_motion_reset, psrc_mobile_virtual_input, PSRCControllerInput,
    PSRCVirtualInput, PSRCVirtualTouch,
};
use model::SessionConfig;
use packets::*;
pub use packets::{psrc_mobile_clock_ns, psrc_mobile_packet_free, PSRCMediaPacket};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex, OnceLock,
    },
    thread::JoinHandle,
    time::Duration,
};

pub(super) enum Command {
    Pin(String),
    Resume,
    Pause,
    VideoStalled(u64),
    MicrophoneMuted {
        generation: u64,
        muted: bool,
    },
    AudioSettings(audio::Settings),
    MicrophoneReset {
        generation: u64,
    },
    MicrophonePcm {
        generation: u64,
        revision: u64,
        pcm: [f32; 480],
        at: std::time::Instant,
    },
    DecoderRejected {
        frame: u16,
        generation: u64,
    },
    Idr,
    Home,
    KeyboardText(String),
    KeyboardClose(bool),
}
pub(super) struct Session {
    id: u64,
    generation: AtomicU64,
    microphone_revision: AtomicU64,
    token: app_core::CancellationToken,
    stopping: AtomicBool,
    sleep_on_stop: AtomicBool,
    packets: PacketQueue,
    commands: SyncSender<Command>,
    input: Mutex<input::InputQueue>,
    input_ready: AtomicBool,
    worker: Mutex<Option<JoinHandle<Result<(), String>>>>,
    credential_ack: Mutex<Option<SyncSender<bool>>>,
    authorization: Mutex<Option<Arc<MobileAuthorization>>>,
}
fn sessions() -> &'static Mutex<HashMap<u64, Arc<Session>>> {
    static SESSIONS: OnceLock<Mutex<HashMap<u64, Arc<Session>>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}
pub(super) fn lookup(id: u64) -> Result<Arc<Session>, String> {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| "session_closed".into())
}
pub(super) fn open(input: &Value, token: &app_core::CancellationToken) -> Result<Value, String> {
    let config: SessionConfig =
        serde_json::from_str(super::field(input, "config")?).map_err(|_| "invalid_session")?;
    config.validate()?;
    if let Some(remote) = &config.remote {
        super::remote::account(&remote.account_id)?;
        if let Some(device) = &remote.device {
            super::remote::device(device)?;
        }
        if !std::path::Path::new(&remote.storage_directory).is_absolute() {
            return Err("invalid_input".into());
        }
    }
    if token.is_cancelled() {
        return Err("cancelled".into());
    }
    epoch();
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (commands, receiver) = mpsc::sync_channel(128);
    let session = Arc::new(Session {
        id,
        generation: AtomicU64::new(1),
        microphone_revision: AtomicU64::new(1),
        token: token.clone(),
        stopping: AtomicBool::new(false),
        sleep_on_stop: AtomicBool::new(false),
        packets: PacketQueue::default(),
        commands,
        input: Mutex::new(input::InputQueue::default()),
        input_ready: AtomicBool::new(false),
        worker: Mutex::new(None),
        credential_ack: Mutex::new(None),
        authorization: Mutex::new(None),
    });
    {
        let mut registry = sessions().lock().unwrap_or_else(|e| e.into_inner());
        if registry.len() >= 4 {
            return Err("session_limit".into());
        }
        registry.insert(id, session.clone());
    }
    let worker_session = session.clone();
    let trace_scope = crate::logging::Scope::current();
    let worker = std::thread::Builder::new()
        .name(format!("psrc-media-{id}"))
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                trace_scope.enter(|| worker::run(config, &worker_session, receiver))
            }))
            .unwrap_or_else(|_| Err("session_worker_panic".into()));
            if let Err(error) = &result {
                let _ = worker_session.packets.push(Packet::new(
                    EVENT,
                    worker_session.generation.load(Ordering::Acquire),
                    json!({"event":"fatal","message":error}),
                    Vec::new(),
                ));
            }
            worker_session.packets.close();
            result
        });
    match worker {
        Ok(worker) => *session.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(worker),
        Err(_) => {
            sessions()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err("session_worker".into());
        }
    }
    if token.is_cancelled() {
        let _ = close(id, false);
        return Err("cancelled".into());
    }
    Ok(json!({"session":id,"generation":1}))
}
pub(super) fn close(id: u64, sleep: bool) -> Result<Value, String> {
    let session = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id)
        .ok_or("session_closed")?;
    session.sleep_on_stop.store(sleep, Ordering::Release);
    session.stopping.store(true, Ordering::Release);
    input::reset(&session);
    session.token.cancel();
    // 工作线程独占领域；远程资源的有限等待发生在领域释放之后。
    let worker = session
        .worker
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let result = match worker {
        Some(worker) => worker
            .join()
            .map_err(|_| "session_worker_panic".to_owned())?,
        None => Ok(()),
    };
    session.packets.close();
    result.map(|_| json!(true))
}
pub(super) fn invoke(input: &Value) -> Result<Value, String> {
    let id: u64 = super::field(input, "session")?
        .parse()
        .map_err(|_| "invalid_session")?;
    if super::field(input, "action")? == "sessionClose" {
        return close(id, input["sleep"].as_str() == Some("true"));
    }
    let session = lookup(id)?;
    let action = super::field(input, "action")?;
    match action {
        "sessionCredentialAck" => {
            let generation: u64 = super::field(input, "generation")?
                .parse()
                .map_err(|_| "invalid_input")?;
            if generation != session.generation.load(Ordering::Acquire) {
                return Err("stale_generation".into());
            }
            let sender = session
                .credential_ack
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .ok_or("credential_ack_unexpected")?;
            sender
                .try_send(input["committed"].as_str() == Some("true"))
                .map_err(|_| "credential_ack_closed")?;
            return Ok(json!(true));
        }
        "sessionAuthorization" => {
            let authorization = session
                .authorization
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .ok_or("remote_identity")?;
            authorization.update(
                super::remote::account(super::field(input, "account")?)?,
                super::field(input, "accessToken")?.into(),
            )?;
            return Ok(json!(true));
        }
        _ => {}
    }
    let command = match action {
        "sessionPin" => Command::Pin(super::field(input, "pin")?.into()),
        "sessionResume" => Command::Resume,
        "sessionPause" => Command::Pause,
        "sessionVideoStalled" => Command::VideoStalled(
            super::field(input, "generation")?
                .parse()
                .map_err(|_| "invalid_input")?,
        ),
        "sessionMicMuted" => {
            let generation = super::field(input, "generation")?
                .parse()
                .map_err(|_| "invalid_input")?;
            if generation != session.generation.load(Ordering::Acquire) {
                return Err("stale_generation".into());
            }
            session.microphone_revision.fetch_add(1, Ordering::AcqRel);
            Command::MicrophoneMuted {
                generation,
                muted: input["muted"].as_str() == Some("true"),
            }
        }
        "sessionAudioSettings" => {
            let settings: audio::Settings = serde_json::from_str(super::field(input, "config")?)
                .map_err(|_| "invalid_audio_settings")?;
            settings.validate()?;
            session.microphone_revision.fetch_add(1, Ordering::AcqRel);
            Command::AudioSettings(settings)
        }
        "sessionDecoderRejected" => Command::DecoderRejected {
            frame: super::field(input, "frame")?
                .parse()
                .map_err(|_| "invalid_input")?,
            generation: super::field(input, "generation")?
                .parse()
                .map_err(|_| "invalid_input")?,
        },
        "sessionIdr" => Command::Idr,
        "sessionHome" => Command::Home,
        "sessionKeyboardText" => Command::KeyboardText(super::field(input, "text")?.into()),
        "sessionKeyboardClose" => Command::KeyboardClose(input["accept"].as_str() == Some("true")),
        _ => return Err("unsupported".into()),
    };
    session
        .commands
        .try_send(command)
        .map_err(|_| "session_command_busy")?;
    Ok(json!(true))
}
/// # Safety
/// output 指向有效可写结构。返回 1 后调用方持有 lease；0 为暂时无数据，-1 为会话结束。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_session_poll(
    id: u64,
    timeout_ms: u32,
    output: *mut PSRCMediaPacket,
) -> i32 {
    if output.is_null() {
        return -1;
    }
    match std::panic::catch_unwind(|| lookup(id)) {
        Ok(Ok(session)) => {
            if let Some(packet) = session
                .packets
                .pop(Duration::from_millis(timeout_ms as u64))
            {
                output.write(PSRCMediaPacket::lease(packet));
                1
            } else if session.packets.is_closed() {
                -1
            } else {
                0
            }
        }
        _ => -1,
    }
}
/// 原生路由重建复位同一录音处理历史，旧代次的复位直接丢弃。
#[no_mangle]
pub extern "C" fn psrc_mobile_microphone_reset(id: u64, generation: u64) -> i32 {
    match lookup(id) {
        Ok(session) => {
            if session.generation.load(Ordering::Acquire) != generation {
                return 0;
            }
            session.microphone_revision.fetch_add(1, Ordering::AcqRel);
            i32::from(
                session
                    .commands
                    .try_send(Command::MicrophoneReset { generation })
                    .is_ok(),
            )
        }
        Err(_) => -1,
    }
}

/// # Safety
/// data 指向有效 480 样本、48kHz 单声道 float32 数据。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_microphone_pcm(
    id: u64,
    generation: u64,
    data: *const f32,
    length: usize,
) -> i32 {
    if data.is_null() || length != 480 {
        return -1;
    }
    let samples = std::slice::from_raw_parts(data, length);
    if samples.iter().any(|v| !v.is_finite()) {
        return -1;
    }
    match lookup(id) {
        Ok(session) => {
            if session.generation.load(Ordering::Acquire) != generation
                || session.stopping.load(Ordering::Acquire)
            {
                return 0;
            }
            if session
                .commands
                .try_send(Command::MicrophonePcm {
                    generation,
                    revision: session.microphone_revision.load(Ordering::Acquire),
                    pcm: samples.try_into().unwrap(),
                    at: std::time::Instant::now(),
                })
                .is_ok()
            {
                1
            } else {
                0
            }
        }
        Err(_) => -1,
    }
}
