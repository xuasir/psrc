pub mod config;
mod direct;
mod logging;
mod native;
mod power;
mod transaction;
mod worker;
use crate::error::{AppError, AppResult};
pub use config::{ConnectionRoute, PlayerAction, PlayerConfig};
use native::NativeMedia;
use psrc_media::{diagnostics::Statistics, stream::MediaCounters};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
};
use tauri::Manager;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackPhase {
    #[default]
    Idle,
    Connecting,
    AwaitingPin,
    Buffering,
    Playing,
    Paused,
    Recovering,
    Stopping,
    Failed,
    Ended,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackCapabilities {
    pub hdr: bool,
    pub wide_color: bool,
    pub metal_fx: bool,
    pub microphone: bool,
}
impl Default for PlaybackCapabilities {
    fn default() -> Self {
        let apple = cfg!(target_os = "macos");
        Self {
            hdr: cfg!(any(target_os = "macos", target_os = "windows")),
            wide_color: apple,
            metal_fx: apple,
            microphone: cfg!(any(target_os = "macos", target_os = "windows")),
        }
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub supported: bool,
    pub capabilities: PlaybackCapabilities,
    pub phase: PlaybackPhase,
    pub host_id: Option<String>,
    pub generation: u64,
    pub route: ConnectionRoute,
    pub device_id: Option<String>,
    pub config: PlayerConfig,
    pub first_media: bool,
    pub login_pin_incorrect: Option<bool>,
    pub keyboard_text: Option<String>,
    pub display_prohibited: bool,
    pub microphone_muted: bool,
    pub microphone_pending: bool,
    pub retry_attempts: u32,
    pub statistics: Statistics,
    pub counters: MediaCounters,
    pub rtt_ms: Option<f64>,
    pub bitrate_kbps: f64,
    pub dropped_packets: u64,
    pub warning: Option<String>,
    pub error: Option<String>,
}
impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            supported: cfg!(any(target_os = "macos", target_os = "windows")),
            capabilities: PlaybackCapabilities::default(),
            phase: PlaybackPhase::Idle,
            host_id: None,
            generation: 0,
            route: ConnectionRoute::Direct,
            device_id: None,
            config: PlayerConfig::default(),
            first_media: false,
            login_pin_incorrect: None,
            keyboard_text: None,
            display_prohibited: false,
            microphone_muted: true,
            microphone_pending: false,
            retry_attempts: 0,
            statistics: Statistics::default(),
            counters: MediaCounters::default(),
            rtt_ms: None,
            bitrate_kbps: 0.,
            dropped_packets: 0,
            warning: None,
            error: None,
        }
    }
}
struct QueuedAction {
    generation: u64,
    action: PlayerAction,
}
struct Player {
    native: Arc<NativeMedia>,
    window: tauri::Window,
    stop: Arc<AtomicBool>,
    sleep: Arc<AtomicBool>,
    actions: SyncSender<QueuedAction>,
    state: Mutex<worker::PlayerState>,
}
impl Drop for Player {
    fn drop(&mut self) {
        let native = self.native.clone();
        let window = self.window.clone();
        let app = window.app_handle().clone();
        if let Err(error) = app.run_on_main_thread(move || {
            native.detach();
            let _ = window.destroy();
        }) {
            log::warn!("串流窗口退出调度：{error}");
        }
    }
}
pub(super) struct PlayerManager {
    active: Mutex<Option<Arc<Player>>>,
    snapshot: Mutex<PlaybackSnapshot>,
    generation: AtomicU64,
    pub(super) closing: AtomicBool,
    pub(super) operation: tokio::sync::Mutex<()>,
    config_file: Option<PathBuf>,
}
impl PlayerManager {
    pub fn new(config_file: Option<PathBuf>) -> Self {
        let mut snapshot = PlaybackSnapshot::default();
        if let Some(path) = &config_file {
            if let Ok(bytes) = std::fs::read(path) {
                match serde_json::from_slice::<PlayerConfig>(&bytes) {
                    Ok(config) if config.validate().is_ok() => snapshot.config = config,
                    _ => log::warn!("串流配置读取失败，使用默认配置"),
                }
            }
        }
        Self {
            active: Mutex::new(None),
            snapshot: Mutex::new(snapshot),
            generation: AtomicU64::new(1),
            closing: AtomicBool::new(false),
            operation: tokio::sync::Mutex::new(()),
            config_file,
        }
    }
    pub fn is_active(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
    fn active(&self) -> Option<Arc<Player>> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel)
    }
    fn save(&self, config: &PlayerConfig) -> AppResult<()> {
        let path = self
            .config_file
            .as_ref()
            .ok_or_else(|| AppError::Internal("串流配置存储路径不可用".into()))?;
        crate::shell::storage::save_json(path, config)
    }
    pub fn request_stop(&self) {
        self.closing.store(true, Ordering::Release);
        if let Some(player) = self.active() {
            player.stop.store(true, Ordering::Release);
        }
    }
    pub fn request_stop_with_sleep(&self) {
        if let Some(player) = self.active() {
            player.sleep.store(true, Ordering::Release);
        }
        self.request_stop();
    }
    fn publish(&self, app: &tauri::AppHandle, snapshot: PlaybackSnapshot) {
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = snapshot.clone();
        if let Err(error) =
            crate::shell::runtime_logs::event(app, crate::shell::events::PLAYBACK_UPDATED, snapshot)
        {
            log::warn!("串流状态发布：{error}");
        }
    }
}

async fn on_main<T: Send + 'static>(
    app: tauri::AppHandle,
    run: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(run());
    })?;
    receiver
        .await
        .map_err(|_| AppError::Internal("串流主线程任务已取消".into()))?
}

impl super::SessionService {
    pub fn focus_player(&self) -> AppResult<()> {
        let player = self
            .player
            .active()
            .ok_or_else(|| AppError::InvalidParams("串流窗口已结束".into()))?;
        player.window.unminimize()?;
        player.window.show()?;
        player.window.set_focus()?;
        Ok(())
    }
    pub async fn start_streaming(
        &self,
        host_id: String,
        config: Option<PlayerConfig>,
        route: ConnectionRoute,
        device_id: Option<String>,
    ) -> AppResult<PlaybackSnapshot> {
        let _operation = self.player.operation.lock().await;
        if self.player.closing.load(Ordering::Acquire) {
            return Err(AppError::InvalidParams("应用正在退出".into()));
        }
        if self.player.is_active() {
            return Err(AppError::InvalidParams(
                "当前串流正在运行或退出清理中".into(),
            ));
        }
        let config = config.unwrap_or_else(|| self.player.snapshot().config);
        config.validate()?;
        let host = self
            .repository
            .get_host_by_id(&host_id)
            .map_err(|_| AppError::NotFound(host_id.clone()))?;
        if self
            .with_domain(|domain| Ok(domain.snapshot()))?
            .active_host_id
            .is_some()
        {
            return Err(AppError::InvalidParams("请结束当前会话后开始串流".into()));
        }
        self.player.save(&config)?;
        let generation = self.player.next_generation();
        let snapshot = PlaybackSnapshot {
            host_id: Some(host_id),
            generation,
            config: config.clone(),
            route,
            device_id,
            phase: PlaybackPhase::Connecting,
            ..Default::default()
        };
        let initial = snapshot.clone();
        let app = self.app_handle.clone();
        let owner = app.clone();
        let player = on_main(app, move || {
            let private = owner
                .state::<crate::AppState>()
                .settings
                .get_snapshot()
                .streamer_mode;
            let window = tauri::WindowBuilder::new(&owner, format!("stream-{generation}"))
                .title(if private {
                    "PlayStation · PSRC".into()
                } else {
                    format!("{} · PSRC", host.name)
                })
                .inner_size(1280., 720.)
                .min_inner_size(480., 270.)
                .build()?;
            let native = match NativeMedia::create(&window, &config) {
                Ok(native) => native,
                Err(error) => {
                    let _ = window.destroy();
                    return Err(error);
                }
            };
            let stop = Arc::new(AtomicBool::new(false));
            let sleep = Arc::new(AtomicBool::new(false));
            let cancellation = Arc::downgrade(&stop);
            let sleeping = Arc::downgrade(&sleep);
            let close_app = owner.clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if let Some(stop) = cancellation.upgrade() {
                        api.prevent_close();
                        let settings = close_app.state::<crate::AppState>().settings.get_snapshot();
                        if settings.disconnect_action == "askEveryTime" {
                            crate::request_close_confirmation(&close_app, "stream");
                        } else {
                            if let Some(sleep) = sleeping.upgrade() {
                                sleep.store(
                                    settings.disconnect_action == "sleepConsole",
                                    Ordering::Release,
                                );
                            }
                            stop.store(true, Ordering::Release);
                        }
                    }
                }
            });
            let (actions, receiver) = mpsc::sync_channel(64);
            Ok(Arc::new(Player {
                native,
                window,
                stop,
                sleep,
                actions,
                state: Mutex::new(worker::PlayerState::new(initial, receiver)),
            }))
        })
        .await?;
        let mut active = self.player.active.lock().unwrap_or_else(|e| e.into_inner());
        // 原生窗口创建期间主循环仍处理退出；发布与接管在同一生命周期锁内提交。
        if self.player.closing.load(Ordering::Acquire) {
            return Err(AppError::InvalidParams("应用正在退出".into()));
        }
        self.player.publish(&self.app_handle, snapshot.clone());
        *active = Some(player);
        Ok(snapshot)
    }
    pub async fn configure_player(
        &self,
        generation: u64,
        config: PlayerConfig,
    ) -> AppResult<PlaybackSnapshot> {
        let _operation = self.player.operation.lock().await;
        config.validate()?;
        let current = self.player.snapshot();
        if generation != current.generation {
            return Err(AppError::InvalidParams(
                "串流代次已更新，请刷新后操作".into(),
            ));
        }
        if let Some(player) = self.player.active() {
            if !current.config.allows_live_update(&config) {
                return Err(AppError::InvalidParams(
                    "分辨率、编码、帧率、码率、模式及网络参数在重新连接时生效".into(),
                ));
            }
            let manager = self.player.clone();
            let app = self.app_handle.clone();
            return on_main(app.clone(), move || {
                // 提交与媒体工作域共用状态锁，保留提交瞬间的代次、阶段和统计。
                let mut state = player.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.snapshot.generation != generation || player.stop.load(Ordering::Acquire) {
                    return Err(AppError::InvalidParams(
                        "串流状态已更新，请刷新后操作".into(),
                    ));
                }
                transaction::commit(
                    &state.snapshot.config,
                    &config,
                    |value| player.native.configure(&state.native_config(value)),
                    |value| manager.save(value),
                    || {
                        player.stop.store(true, Ordering::Release);
                    },
                )?;
                if state.snapshot.config.voice_processing != config.voice_processing
                    || state.snapshot.config.audio_buffer_ms != config.audio_buffer_ms
                    || state.snapshot.config.output_device_id != config.output_device_id
                {
                    state.reset_voice();
                }
                if state.snapshot.config.input_device_id != config.input_device_id {
                    state.reset_voice();
                }
                state.snapshot.config = config;
                state.invalidate_audio_route();
                let snapshot = state.snapshot.clone();
                manager.publish(&app, snapshot.clone());
                Ok(snapshot)
            })
            .await;
        }
        self.player.save(&config)?;
        let mut snapshot = self.player.snapshot();
        snapshot.config = config;
        self.player.publish(&self.app_handle, snapshot.clone());
        Ok(snapshot)
    }
    pub async fn player_action(
        &self,
        generation: u64,
        action: PlayerAction,
    ) -> AppResult<PlaybackSnapshot> {
        let current = self.player.snapshot();
        if current.generation != generation {
            return Err(AppError::InvalidParams(
                "串流代次已更新，请刷新后操作".into(),
            ));
        }
        let Some(player) = self.player.active() else {
            if matches!(action, PlayerAction::Retry) {
                return self
                    .start_streaming(
                        current
                            .host_id
                            .ok_or_else(|| AppError::InvalidParams("请选择主机".into()))?,
                        Some(current.config),
                        current.route,
                        current.device_id,
                    )
                    .await;
            }
            return Err(AppError::InvalidParams("当前串流已结束".into()));
        };
        crate::shell::runtime_logs::record(
            "player.action",
            "player",
            serde_json::json!({
                "generation":generation, "action":action.name(),
            }),
        );
        if let PlayerAction::Stop { put_to_sleep } = action {
            player.sleep.store(put_to_sleep, Ordering::Release);
            player.stop.store(true, Ordering::Release);
        } else {
            player
                .actions
                .try_send(QueuedAction { generation, action })
                .map_err(|_| AppError::Internal("串流操作队列繁忙或已结束".into()))?;
        }
        Ok(current)
    }
}
