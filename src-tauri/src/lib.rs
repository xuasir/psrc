use std::sync::Arc;

pub mod error;
pub mod mods;
pub mod shell;

pub use shell::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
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
