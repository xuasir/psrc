//! 本地真实协议 → 正式桌面 RPC/SessionService → 原生媒体与退出处理。
mod peer;
use crate::{mods, shell, AppState};
use app_hosts::HostRepository;
use app_session::RegistrationRecordSink;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::Manager;

#[derive(Default)]
struct MemoryCredentials(Mutex<HashMap<String, app_core::HostRegistrationRecord>>);
impl app_session::RegistrationCredentialStore for MemoryCredentials {
    fn write(
        &self,
        reference: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), app_session::SessionError> {
        self.0
            .lock()
            .unwrap()
            .insert(reference.into(), record.clone());
        Ok(())
    }
    fn read(
        &self,
        reference: &str,
    ) -> Result<app_core::HostRegistrationRecord, app_session::SessionError> {
        self.0
            .lock()
            .unwrap()
            .get(reference)
            .cloned()
            .ok_or(app_session::SessionError::Unavailable)
    }
    fn remove(&self, reference: &str) -> Result<(), app_session::SessionError> {
        self.0.lock().unwrap().remove(reference);
        Ok(())
    }
}
struct Storage(PathBuf);
impl Storage {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "psrc-desktop-smoke-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        std::fs::create_dir(&directory).unwrap();
        Self(directory)
    }
}
impl Drop for Storage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn run() {
    let storage = Storage::new();
    shell::runtime_logs::init_at(storage.0.join("runtime-logs")).unwrap();
    let config_file = storage.0.join("streaming-settings.json");
    let mut context = crate::app_context();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "com.xuasir.psrc.desktop-smoke".into();
    let (done, result) = mpsc::channel();
    let app = tauri::Builder::default().setup(move |app| {
        let handle = app.handle().clone();
        tauri::WindowBuilder::new(&handle, "main").title("PSRC desktop smoke").visible(false).build()?;
        let console = peer::Console::start();
        let repository = Arc::new(app_hosts::InMemoryHostRepository::empty());
        let host = repository.upsert_manual_host(app_core::ManualHostDraft { id:None,
            name:"Desktop Local Console".into(), address:"127.0.0.1".into(), platform:app_core::HostPlatform::Ps5, labels:vec![], note:None }).unwrap();
        let credentials = Arc::new(MemoryCredentials::default());
        let record: app_core::HostRegistrationRecord = serde_json::from_value(json!({
            "target":{"profile":"ps5V1", "registrationPort":9295, "sessionPort":console.control_port},
            "rpRegistKey":"0123456789abcdef", "rpKey":"000306090c0f1215181b1e2124272a2d", "rpKeyType":0,
            "serverMac":"aabbccddeeff", "completedAt":"2026-12-05T00:00:00Z"
        })).unwrap();
        app_session::CredentialBackedRegistrationSink::new(repository.clone(), credentials.clone())
            .persist_registration_record(&host.id, &record).unwrap();
        let host_id = host.id;
        let (source, sender) = mods::session::create_session_transport_event_bus();
        let session = Arc::new(mods::session::SessionService::new_with_storage(handle.clone(), repository.clone(),
            Box::new(source), credentials, Some(config_file.clone())));
        let hosts = Arc::new(mods::hosts::HostsService::new_with_discovery_event_source(handle.clone(), repository.clone(), Box::new(mods::hosts::NoopHostDiscoveryEventSource)));
        let account = Arc::new(mods::account::AccountService::signed_out_for_smoke(handle.clone(), repository));
        let mut tasks = app_core::BackgroundTasks::default();
        tasks.push(session.spawn_transport_event_pump(Duration::from_millis(200)));
        tasks.push(session.spawn_media_event_pump());
        app.manage(AppState { background_tasks:Arc::new(tasks), shutdown_started:Arc::default(), shutdown_finished:Arc::default(), exit_approved:Arc::default(),
            app_state:Arc::new(mods::app_state::AppStateService::new(handle.clone())), hosts, session:session.clone(),
            session_transport:session, session_transport_sender:Arc::new(sender),
            controllers:mods::controllers::ControllerService::new(&handle), settings:Arc::new(mods::settings::SettingsService::new()), account });
        std::thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tauri::async_runtime::block_on(scenario(&handle, console, config_file, host_id));
            }));
            done.send(outcome).unwrap();
            handle.exit(0);
        });
        Ok(())
    }).invoke_handler(tauri::generate_handler![shell::rpc::rpc_invoke]).build(context).expect("真实 Tauri 验收宿主构建");
    let (watchdog_stop, watchdog) = mpsc::channel();
    let timeout_handle = app.handle().clone();
    let timeout = std::thread::spawn(move || {
        if watchdog.recv_timeout(Duration::from_secs(25)).is_err() {
            eprintln!("桌面整链验收超过 25 秒；检查 Tauri Ready 与系统运行环境");
            timeout_handle.exit(1);
        }
    });
    let code = app.run_return(|handle, event| {
        // Ready 尚未发生时仍允许验收 watchdog 结束运行；正常路径复用生产退出处理。
        if handle.try_state::<AppState>().is_some() {
            crate::handle_run_event(handle, event);
        }
    });
    let _ = watchdog_stop.send(());
    timeout.join().unwrap();
    if let Err(error) = result
        .recv_timeout(Duration::from_secs(2))
        .expect("验收工作域完成")
    {
        std::panic::resume_unwind(error);
    }
    let status = shell::runtime_logs::status().unwrap();
    let contents = std::fs::read_to_string(&status.trace_path).unwrap();
    let records: Vec<Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for action in ["pause", "resume"] {
        assert!(records
            .iter()
            .any(|record| record["event"] == "player.action-result"
                && record["payload"]["action"] == action
                && record["payload"]["result"] == "ok"));
    }
    assert!(records.iter().any(|record| record["event"] == "player.end"));
    let preparations: Vec<_> = records
        .iter()
        .filter(|record| {
            record["event"] == "player.direct-preparation"
                && record["payload"]["stage"] == "prepared"
        })
        .collect();
    assert_eq!(preparations.len(), 2, "初次串流与暂停恢复均重新准备主机");
    assert_ne!(
        preparations[0]["payload"]["generation"],
        preparations[1]["payload"]["generation"]
    );
    assert_eq!(
        records
            .iter()
            .filter(|record| record["event"] == "player.direct-preparation"
                && record["payload"]["stage"] == "hostReady")
            .count(),
        2
    );
    assert_eq!(status.dropped_records, 0);
    assert_eq!(status.io_failures, 0);
    assert_eq!(records.last().unwrap()["event"], "trace.checkpoint");
    assert_eq!(records.last().unwrap()["payload"]["shutdown"], true);
    assert!(!contents.contains("0123456789abcdef"));
    assert_eq!(code, 0);
    println!("Desktop 整链冒烟通过：真实 Tauri RPC、加密控制/Senkusha/Takion、FEC、硬解/呈现/PCM、配置、暂停恢复及退出回收与日志采集。");
}

async fn rpc(app: &tauri::AppHandle, method: &str, params: Option<Value>) -> Value {
    let response = shell::rpc::rpc_invoke(
        shell::rpc::RpcInvokePayload {
            namespace: "session".into(),
            method: method.into(),
            params,
        },
        app.clone(),
    )
    .await;
    assert!(
        response.ok,
        "桌面 RPC {method}：{:?}",
        response.error.map(|e| (e.code, e.message))
    );
    response.data.unwrap()
}
async fn playback(app: &tauri::AppHandle, condition: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let value = rpc(app, "getPlayback", None).await;
        assert_ne!(value["phase"], "failed", "{value}");
        if condition(&value) {
            return value;
        }
        assert!(Instant::now() < deadline, "桌面播放状态超时：{value}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
async fn action(app: &tauri::AppHandle, generation: u64, action: Value) {
    rpc(
        app,
        "playerAction",
        Some(json!({"generation":generation, "request":action})),
    )
    .await;
}
async fn scenario(
    app: &tauri::AppHandle,
    console: peer::Console,
    config_file: PathBuf,
    host_id: String,
) {
    let opened = rpc(
        app,
        "startStreaming",
        Some(json!({"hostId":host_id, "route":"direct"})),
    )
    .await;
    assert_eq!(opened["phase"], "connecting");
    let generation = opened["generation"].as_u64().unwrap();
    let first = playback(app, |value| {
        value["phase"] == "playing"
            && value["statistics"]["audioPlayedFrames"]
                .as_u64()
                .unwrap_or(0)
                > 0
    })
    .await;
    assert_eq!(first["generation"], generation);
    assert_eq!(first["statistics"]["cpuPixelCopies"], 0);
    assert_eq!(first["statistics"]["width"], 128);
    assert_eq!(first["statistics"]["height"], 72);
    assert!(first["statistics"]["decoded"].as_u64().unwrap() > 0);
    assert!(first["statistics"]["presented"].as_u64().unwrap() > 0);
    assert!(first["counters"]["recovered"].as_u64().unwrap() > 0);
    let client = console
        .clients
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    let mut config = first["config"].clone();
    config["volume"] = json!(0.4);
    let configured = rpc(
        app,
        "configurePlayer",
        Some(json!({"generation":generation, "config":config})),
    )
    .await;
    assert_eq!(configured["phase"], "playing");
    assert_eq!(configured["config"]["volume"], 0.4);
    let saved: Value = serde_json::from_slice(&std::fs::read(config_file).unwrap()).unwrap();
    assert_eq!(saved["volume"], 0.4);
    action(app, generation, json!({"action":"pause"})).await;
    playback(app, |value| value["phase"] == "paused").await;
    assert_eq!(
        console
            .released
            .recv_timeout(Duration::from_secs(1))
            .unwrap(),
        0
    );
    assert!(
        std::net::UdpSocket::bind(client).is_ok(),
        "暂停释放正式媒体 UDP 端口"
    );
    action(app, generation, json!({"action":"resume"})).await;
    let rebuilt = playback(app, |value| {
        value["phase"] == "playing" && value["generation"].as_u64().unwrap_or(0) > generation
    })
    .await;
    let next_generation = rebuilt["generation"].as_u64().unwrap();
    assert_eq!(rebuilt["config"]["volume"], 0.4);
    let client = console
        .clients
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    action(
        app,
        next_generation,
        json!({"action":"stop", "putToSleep":false}),
    )
    .await;
    playback(app, |value| value["phase"] == "ended").await;
    assert_eq!(
        console
            .released
            .recv_timeout(Duration::from_secs(1))
            .unwrap(),
        1
    );
    assert!(
        std::net::UdpSocket::bind(client).is_ok(),
        "退出释放正式媒体 UDP 端口"
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while app
        .windows()
        .keys()
        .any(|label| label.starts_with("stream-"))
    {
        assert!(Instant::now() < deadline, "原生播放器窗口退出回收超时");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    console.join();
}
