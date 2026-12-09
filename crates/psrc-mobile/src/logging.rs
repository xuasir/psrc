//! 共享 PSN 阶段日志沿移动宿主现有 stderr 出口输出。
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::sync::Once;

struct PsnLogger;
impl Log for PsnLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info
            && (metadata.target() == "psengine_remote"
                || metadata.target().starts_with("psengine_remote::"))
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[psn] {} {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

pub(super) fn init() {
    static INIT: Once = Once::new();
    static LOGGER: PsnLogger = PsnLogger;
    INIT.call_once(|| {
        // 仅成功取得全局 logger 时设置级别，保留已安装宿主接收器的配置。
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(LevelFilter::Info);
        }
    });
}
