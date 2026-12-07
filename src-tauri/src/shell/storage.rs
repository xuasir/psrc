use crate::error::{AppError, AppResult};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
static SERIAL: AtomicU64 = AtomicU64::new(0);
struct Pending(PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub fn save_json(path: &Path, value: &impl serde::Serialize) -> AppResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::Internal("配置存储目录无效".into()))?;
    fs::create_dir_all(parent).map_err(|e| AppError::Internal(format!("创建配置目录：{e}")))?;
    let pending = Pending(parent.join(format!(
        ".psrc-settings-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&pending.0)
        .map_err(|e| AppError::Internal(format!("创建配置文件：{e}")))?;
    file.write_all(&serde_json::to_vec_pretty(value)?)
        .and_then(|_| file.sync_all())
        .map_err(|e| AppError::Internal(format!("写入配置：{e}")))?;
    drop(file);
    fs::rename(&pending.0, path).map_err(|e| AppError::Internal(format!("提交配置：{e}")))?;
    Ok(())
}
