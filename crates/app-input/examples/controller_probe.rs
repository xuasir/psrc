//! 原生设备/触觉端点的只读现场诊断，退出同步回收两个执行线程。
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() {
    let host = app_input::host::Host::new(app_input::Config::default());
    std::thread::sleep(std::time::Duration::from_millis(500));
    println!(
        "{}",
        serde_json::to_string_pretty(&host.snapshot()).unwrap()
    );
    host.shutdown();
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn main() {}
