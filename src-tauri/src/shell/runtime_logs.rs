//! 开发构建固定写当前 checkout；热路径通过有界队列交给独立日志线程。
mod projection;
mod writer;

use serde::Serialize;
use serde_json::{json, Value};
use std::{
    io,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use writer::{Command, Writer};

const QUEUE_CAPACITY: usize = 1024;
const MAX_ROW_BYTES: usize = 16 * 1024;
static LOGS: OnceLock<RuntimeLogs> = OnceLock::new();

#[derive(Default)]
struct Health {
    dropped: AtomicU64,
    io_failures: AtomicU64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub directory: String,
    pub trace_path: String,
    pub dropped_records: u64,
    pub io_failures: u64,
}

struct RuntimeLogs {
    rows: mpsc::SyncSender<Value>,
    control: mpsc::Sender<Command>,
    health: Arc<Health>,
    path: Arc<Mutex<PathBuf>>,
    directory: PathBuf,
    start: Instant,
}

impl RuntimeLogs {
    fn open(directory: PathBuf, max_bytes: u64, retain: usize) -> io::Result<Self> {
        let health = Arc::new(Health::default());
        let path = Arc::new(Mutex::new(PathBuf::new()));
        let mut writer = Writer::new(&directory, max_bytes, retain, path.clone(), health.clone())?;
        let (rows, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let (control, commands) = mpsc::channel();
        std::thread::Builder::new()
            .name("psrc-runtime-logs".into())
            .spawn(move || writer.run(receiver, commands))?;
        Ok(Self {
            rows,
            control,
            health,
            path,
            directory,
            start: Instant::now(),
        })
    }
    fn record(&self, event: &str, source: &str, payload: Value) {
        let row = json!({"schemaVersion":1, "at":chrono::Utc::now().to_rfc3339(),
            "elapsedMs":self.start.elapsed().as_millis() as u64,
            "event":event, "source":source, "payload":payload});
        if serde_json::to_vec(&row).map_or(true, |bytes| bytes.len() > MAX_ROW_BYTES)
            || self.rows.try_send(row).is_err()
        {
            self.health.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn sync(&self, shutdown: bool) -> io::Result<()> {
        let (reply, receiver) = mpsc::channel();
        self.control
            .send(Command { shutdown, reply })
            .map_err(|_| io::Error::other("日志写入线程已结束"))?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| io::Error::other("日志刷新超时"))?
    }
    fn status(&self) -> Status {
        Status {
            directory: self.directory.to_string_lossy().into_owned(),
            trace_path: self
                .path
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .to_string_lossy()
                .into_owned(),
            dropped_records: self.health.dropped.load(Ordering::Relaxed),
            io_failures: self.health.io_failures.load(Ordering::Relaxed),
        }
    }
}

pub fn init() -> io::Result<()> {
    init_at(root())
}

pub(crate) fn init_at(directory: PathBuf) -> io::Result<()> {
    let logs = RuntimeLogs::open(directory, 16 * 1024 * 1024, 8)?;
    LOGS.set(logs)
        .map_err(|_| io::Error::other("日志已初始化"))?;
    record(
        "app.start",
        "app",
        json!({"version":env!("CARGO_PKG_VERSION"),
        "platform":std::env::consts::OS, "arch":std::env::consts::ARCH,
        "build":if cfg!(debug_assertions) {"debug"} else {"release"}}),
    );
    Ok(())
}

fn root() -> PathBuf {
    #[cfg(debug_assertions)]
    {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("project root")
            .join("runtime-logs")
    }
    #[cfg(not(debug_assertions))]
    {
        #[cfg(target_os = "macos")]
        {
            if let Some(home) = std::env::var_os("HOME") {
                return PathBuf::from(home).join("Library/Logs/com.xuasir.psrc/runtime-logs");
            }
        }
        std::env::temp_dir().join("psrc/runtime-logs")
    }
}

pub fn record(event: &str, source: &str, payload: Value) {
    if let Some(logs) = LOGS.get() {
        logs.record(event, source, payload);
    }
}

/// 故障只保存固定类别和数值状态，远端正文与输入材料留在各业务边界。
pub fn failure_summary(error: &crate::error::AppError) -> Value {
    use crate::error::AppError;
    let mut value = json!({"code":error.code(), "category":failure_category(&error.to_string())});
    match error {
        AppError::RemotePairingFailure {
            kind, psn_failure, ..
        } => {
            value["category"] = json!(kind);
            value["psnFailure"] = json!(psn_failure);
        }
        AppError::RegistrationFailure { kind, .. } => {
            value["kind"] = json!(match kind.as_str() {
                "cancelled" | "timeout" | "network" | "protocol" | "storage" => kind.as_str(),
                _ => "unknown",
            });
        }
        AppError::RegistrationRejected { status_code, .. } => {
            value["statusCode"] = json!(status_code);
        }
        _ => {}
    }
    value
}

pub fn failure_category(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    for (words, category) in [
        (&["timeout", "超时"][..], "timeout"),
        (&["cancel", "取消"][..], "cancelled"),
        (
            &["authorization", "unauthorized", "授权", "401"][..],
            "authorization",
        ),
        (&["microphone", "麦克风", "录音"][..], "microphone"),
        (&["audio", "音频"][..], "audio"),
        (&["gpu", "metal", "呈现"][..], "render"),
        (&["decode", "解码"][..], "decode"),
        (&["keychain", "钥匙串", "凭据"][..], "credentials"),
        (&["http", "sony"][..], "service"),
        (&["socket", "network", "连接", "网络"][..], "transport"),
        (&["storage", "disk", "配置", "存储"][..], "storage"),
    ] {
        if words.iter().any(|word| lower.contains(word)) {
            return category;
        }
    }
    "unknown"
}

/// 固定原因及数值状态进入日志，完整错误原文继续留在业务界面。
pub fn diagnostic_summary(message: &str) -> Value {
    let mut value = json!({"category":failure_category(message)});
    let lower = message.to_ascii_lowercase();
    for (needle, reason) in [
        ("80108b10", "console_in_use"),
        ("connection refused", "control_refused"),
        ("媒体呈现持续停滞", "presentation_stalled"),
        ("等待首帧或声音", "first_media_timeout"),
        ("fec 分片数量不足", "fec_insufficient"),
    ] {
        if lower.contains(needle) {
            value["reason"] = json!(reason);
            break;
        }
    }
    if let Some((_, tail)) = lower.split_once("http ") {
        if let Some(status) = tail
            .get(..3)
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|v| (100..600).contains(v))
        {
            value["httpStatus"] = json!(status);
        }
    }
    if let Some((_, tail)) = lower.split_once("appreason=") {
        let code: String = tail
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == 'x')
            .take(10)
            .collect();
        if let Ok(reason) = u32::from_str_radix(code.trim_start_matches("0x"), 16) {
            value["applicationReason"] = json!(format!("{reason:08x}"));
        }
    }
    value
}
pub fn status() -> Option<Status> {
    LOGS.get().map(RuntimeLogs::status)
}
pub fn flush() -> io::Result<()> {
    LOGS.get().map_or(Ok(()), |logs| logs.sync(false))
}
pub fn shutdown() -> io::Result<()> {
    record("app.exit", "app", json!({"health":status()}));
    LOGS.get().map_or(Ok(()), |logs| logs.sync(true))
}

pub fn install_logger() {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,psrc_lib=info,psengine_remote=info"),
    )
    .format(|buffer, entry| {
        use std::io::Write;
        // 运行日志保存 Rust 位置与级别；业务原因通过显式事件投影记录。
        record(
            "rust.log",
            "rust",
            json!({"level":entry.level().to_string(),
                "target":entry.target(), "file":entry.file(), "line":entry.line()}),
        );
        writeln!(
            buffer,
            "{} {} {}",
            chrono::Utc::now().to_rfc3339(),
            entry.level(),
            entry.args()
        )
    })
    .try_init();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        record(
            "app.panic",
            "rust",
            json!({"file":info.location().map(|p| p.file()),
            "line":info.location().map(|p| p.line())}),
        );
        let _ = flush();
        previous(info);
    }));
}

pub fn frontend(event: &str) -> crate::error::AppResult<()> {
    if !matches!(
        event,
        "mounted" | "vue-error" | "window-error" | "unhandled-rejection" | "rpc-transport-error"
    ) {
        return Err(crate::error::AppError::InvalidParams(
            "前端日志事件无效".into(),
        ));
    }
    record("frontend.event", "frontend", json!({"kind":event}));
    Ok(())
}

pub fn event<T: Serialize + Clone>(
    app: &tauri::AppHandle,
    name: &str,
    payload: T,
) -> tauri::Result<()> {
    if let Ok(value) = serde_json::to_value(&payload) {
        projection::record(name, &value);
    }
    tauri::Emitter::emit(app, name, payload)
}

pub fn open_directory(app: &tauri::AppHandle) -> crate::error::AppResult<()> {
    let logs =
        status().ok_or_else(|| crate::error::AppError::Internal("运行日志初始化失败".into()))?;
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(logs.directory, None::<&str>)
        .map_err(|e| crate::error::AppError::Internal(e.to_string()))
}

#[cfg(test)]
#[path = "runtime_logs/tests.rs"]
mod tests;
