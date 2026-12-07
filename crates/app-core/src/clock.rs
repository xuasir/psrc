use std::sync::Arc;

/// 领域时间由调用方注入；默认实现使用系统 UTC 时间。
pub trait Clock: Send + Sync {
    fn now_rfc3339(&self) -> String;
}

pub type ClockRef = Arc<dyn Clock>;

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_rfc3339(&self) -> String {
        chrono::Utc::now().to_rfc3339()
    }
}

pub fn system_clock() -> ClockRef {
    Arc::new(SystemClock)
}
