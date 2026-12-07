use crate::mods::settings::SettingsProvider;
use std::sync::Arc;
use tauri::Manager;

pub mod error;
pub mod mods;
pub mod shell;

pub use shell::state::AppState;

#[cfg(feature = "desktop-smoke")]
#[path = "../tests/desktop_smoke/mod.rs"]
pub mod desktop_smoke;

pub(crate) fn app_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}
#[cfg(feature = "desktop-smoke")]
#[path = "../../crates/psengine-takion/tests/support/mod.rs"]
#[allow(dead_code)]
mod support;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(error) = shell::runtime_logs::init() {
        eprintln!("运行日志初始化失败：{error}");
    }
    shell::runtime_logs::install_logger();

    let app = tauri::Builder::default()
        // 单实例门控先于仓储加载，避免独立内存快照相互覆盖持久文件。
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            shell::runtime_logs::record("app.second_instance", "app", serde_json::json!({}));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // 各宿主适配复用同一主机仓储和唯一会话。
            let app_state = Arc::new(mods::app_state::AppStateService::new(app.handle().clone()));
            let host_repository =
                mods::hosts::HostsService::create_repository(&app.handle().clone());
            shell::recovery::restore_if_requested(app.handle(), host_repository.as_ref())?;
            let (hosts, _host_discovery_sender) =
                mods::hosts::HostsService::new_with_channel_discovery_event_source(
                    app.handle().clone(),
                    host_repository.clone(),
                );
            let hosts = Arc::new(hosts);
            let account = Arc::new(mods::account::AccountService::new(
                app.handle().clone(),
                host_repository.clone(),
            ));
            let (session, session_transport_sender) =
                mods::session::SessionService::new_with_channel_transport_event_source(
                    app.handle().clone(),
                    host_repository,
                );
            let session = Arc::new(session);
            if account.snapshot().signed_in {
                if let Err(error) = account.client().and_then(|client| {
                    session.configure_remote(
                        client,
                        app_session::remote::RemoteNetworkConfig::default(),
                    )
                }) {
                    log::warn!("PSN 恢复装配：{error}");
                }
            }
            let session_transport_sender = Arc::new(session_transport_sender);
            let session_transport = session.clone();
            let settings = Arc::new(mods::settings::SettingsService::for_app(app.handle()));
            if settings.get_snapshot().window_mode == "fullscreen" {
                if let Some(window) = app.get_webview_window("main") {
                    window.set_fullscreen(true)?;
                }
            }

            let controllers = mods::controllers::ControllerService::new(app.handle());
            let mut background_tasks = app_core::BackgroundTasks::default();
            background_tasks.push(Some(controllers.spawn(app.handle().clone())));
            background_tasks
                .push(hosts.spawn_discovery_event_pump(std::time::Duration::from_millis(500)));
            background_tasks
                .push(session.spawn_transport_event_pump(std::time::Duration::from_millis(200)));
            background_tasks.push(session.spawn_media_event_pump());

            app.manage(shell::state::AppState {
                background_tasks: Arc::new(background_tasks),
                shutdown_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                shutdown_finished: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                exit_approved: Arc::default(),
                app_state,
                hosts,
                session,
                session_transport,
                session_transport_sender,
                settings,
                controllers,
                account,
            });
            shell::runtime_logs::record("app.ready", "app", serde_json::json!({}));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![shell::rpc::rpc_invoke])
        .build(app_context())
        .expect("error while building tauri application");

    app.run(handle_run_event);
}

pub(crate) fn handle_run_event(handle: &tauri::AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::WindowEvent { event: tauri::WindowEvent::Focused(_), .. } = &event {
        if let Some(state) = handle.try_state::<AppState>() {
            let active = handle.windows().values().any(|window| window.is_focused().unwrap_or(false));
            state.controllers.host.active(active);
        }
    }
    if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
        let state = handle.state::<AppState>();
        if state
            .shutdown_finished
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        api.prevent_exit();
        let playback = state.session.playback_snapshot();
        let settings = state.settings.get_snapshot();
        let active = !matches!(
            playback.phase,
            mods::session::player::PlaybackPhase::Idle
                | mods::session::player::PlaybackPhase::Failed
                | mods::session::player::PlaybackPhase::Ended
        );
        if active
            && code.unwrap_or(0) == 0
            && settings.disconnect_action == "askEveryTime"
            && !state
                .exit_approved
                .load(std::sync::atomic::Ordering::Acquire)
        {
            request_close_confirmation(handle, "app");
            return;
        }
        if state
            .shutdown_started
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        if active
            && settings.disconnect_action == "sleepConsole"
            && !state
                .exit_approved
                .load(std::sync::atomic::Ordering::Acquire)
        {
            state.session.request_player_stop_with_sleep();
        } else {
            state.session.request_player_stop();
        }
        state.background_tasks.request_stop();
        state.session.request_registration_cancel();
        let state = state.inner().clone();
        let app = handle.clone();
        // 保持主循环处理原生窗口任务，后台等待协议与媒体域释放资源。
        tauri::async_runtime::spawn(async move {
            let finished = state.shutdown_finished.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                state.hosts.shutdown_discovery();
                let result = state.background_tasks.shutdown();
                // 播放器先提交待机并结束控制域，再收口应用级剩余会话。
                state.session.shutdown_control();
                state.controllers.host.shutdown();
                if let Err(error) = shell::runtime_logs::shutdown() {
                    eprintln!("运行日志退出刷新失败：{error}");
                }
                result
            })
            .await;
            if !matches!(result, Ok(true)) {
                log::warn!("后台任务退出出现异常：{result:?}");
            }
            finished.store(true, std::sync::atomic::Ordering::Release);
            app.exit(0);
        });
    } else if let tauri::RunEvent::WindowEvent {
        label,
        event: tauri::WindowEvent::CloseRequested { api, .. },
        ..
    } = event
    {
        if label == "main" {
            api.prevent_close();
            handle.exit(0);
        }
    }
}

pub(crate) fn request_close_confirmation(handle: &tauri::AppHandle, context: &str) {
    use tauri::Emitter;
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit("closeRequested", serde_json::json!({ "context": context }));
    }
}
