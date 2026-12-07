//! 显式特性启动真实 Tauri/AppKit 运行时，测试对端只使用 loopback。
fn main() {
    #[cfg(target_os = "macos")]
    psrc_lib::desktop_smoke::run();
}
