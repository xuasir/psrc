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

            app.manage(shell::state::AppState { app_state });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![shell::rpc::rpc_invoke])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
