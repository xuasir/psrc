use crate::mods::hosts::bridge::HostDiscoveryBridge;
use crate::mods::session::bridge::SessionTransportBridge;
use std::sync::Arc;
use tauri::Manager;

pub mod error;
pub mod mods;
pub mod shell;

pub use shell::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,psrc_lib=info"),
    )
    .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // 初始化最小应用状态，为后续模块扩展提供统一入口。
            let app_state = Arc::new(mods::app_state::AppStateService::new(app.handle().clone()));
            let host_repository =
                mods::hosts::HostsService::create_repository(&app.handle().clone());
            let (hosts, host_discovery_sender) =
                mods::hosts::HostsService::new_with_channel_discovery_event_source(
                    app.handle().clone(),
                    host_repository.clone(),
                );
            let hosts = Arc::new(hosts);
            let (session, session_transport_sender) =
                mods::session::SessionService::new_with_channel_transport_event_source(
                    app.handle().clone(),
                    host_repository,
                );
            let session = Arc::new(session);
            let session_transport_sender = Arc::new(session_transport_sender);
            let session_transport = session.clone();
            let settings = Arc::new(mods::settings::SettingsService::new());

            hosts.spawn_discovery_event_pump(std::time::Duration::from_millis(500));
            mods::hosts::bridge::StubHostDiscoveryBridge::from_env().start(host_discovery_sender);
            session.spawn_transport_event_pump(std::time::Duration::from_millis(200));
            mods::session::bridge::StubSessionTransportBridge::from_env()
                .start(session.clone(), session_transport_sender.as_ref().clone());

            app.manage(shell::state::AppState {
                app_state,
                hosts,
                session,
                session_transport,
                session_transport_sender,
                settings,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![shell::rpc::rpc_invoke])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
