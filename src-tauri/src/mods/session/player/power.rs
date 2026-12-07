//! 电源保持只跟随当前串流，暂停和域释放时回收系统断言。
#[derive(Default)]
pub(super) struct AwakeGuard {
    process: Option<std::process::Child>,
    #[cfg(target_os = "windows")]
    request: Option<psrc_media::windows::AwakeGuard>,
}
impl AwakeGuard {
    pub fn update(&mut self, enabled: bool) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        if enabled && self.request.is_none() {
            self.request = Some(
                psrc_media::windows::AwakeGuard::new()
                    .map_err(|error| format!("保持系统与屏幕唤醒失败：{error}"))?,
            );
        }
        if enabled && self.process.is_none() {
            #[cfg(target_os = "macos")]
            {
                self.process = Some(
                    std::process::Command::new("/usr/bin/caffeinate")
                        .args(["-d", "-i", "-w", &std::process::id().to_string()])
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .map_err(|_| "保持屏幕唤醒失败")?,
                );
            }
        } else if !enabled {
            self.release();
        }
        Ok(())
    }
    fn release(&mut self) {
        #[cfg(target_os = "windows")]
        self.request.take();
        if let Some(mut process) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}
impl Drop for AwakeGuard {
    fn drop(&mut self) {
        self.release();
    }
}
