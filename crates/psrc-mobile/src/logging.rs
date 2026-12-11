//! 移动宿主安装一个进程内接收器。只投递协议阶段、来源与状态，正文留在原控制台。
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::{
    cell::RefCell,
    ffi::{c_char, CString},
    sync::{Once, OnceLock},
};

type Sink = extern "C" fn(u8, *const c_char, u32, *const c_char, u16, *const c_char, *const c_char);
type Filter = extern "C" fn(u8) -> bool;
static SINK: OnceLock<(Sink, Filter)> = OnceLock::new();

#[derive(Clone, Default)]
pub(super) struct Scope {
    operation: Option<CString>,
    attempt: Option<CString>,
}

thread_local! { static SCOPE: RefCell<Scope> = RefCell::new(Scope::default()); }

impl Scope {
    pub(super) fn new(operation: &str, attempt: Option<&str>) -> Self {
        fn id(value: &str) -> Option<CString> {
            (value.len() == 36 && value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
                .then(|| CString::new(value).ok())
                .flatten()
        }
        Self {
            operation: id(operation),
            attempt: attempt.and_then(id),
        }
    }

    pub(super) fn current() -> Self {
        if let Ok(Some(scope)) = app_session::remote::REMOTE_LOG_CONTEXT.try_with(|value| {
            value
                .as_ref()
                .map(|value| Self::new(&value.operation_id, value.attempt_id.as_deref()))
        }) {
            return scope;
        }
        SCOPE.with(|scope| scope.borrow().clone())
    }

    pub(super) fn remote(&self) -> Option<app_session::remote::RemoteLogContext> {
        Some(app_session::remote::RemoteLogContext {
            operation_id: self.operation.as_ref()?.to_str().ok()?.to_owned(),
            attempt_id: self
                .attempt
                .as_ref()
                .and_then(|id| id.to_str().ok())
                .map(str::to_owned),
        })
    }

    pub(super) fn enter<T>(self, run: impl FnOnce() -> T) -> T {
        struct Restore(Scope);
        impl Drop for Restore {
            fn drop(&mut self) {
                SCOPE.with(|slot| slot.replace(std::mem::take(&mut self.0)));
            }
        }
        let _restore = Restore(SCOPE.with(|slot| slot.replace(self)));
        run()
    }
}

#[no_mangle]
pub extern "C" fn psrc_mobile_trace_set_sink(sink: Sink, filter: Filter) {
    let _ = SINK.set((sink, filter));
    init();
}

fn evidence(message: &str) -> (&'static str, u16) {
    let stage = [
        "push_address",
        "push_handshake",
        "wait_created",
        "start_console",
        "start_accepted",
        "start_snapshot",
        "console_joined",
        "registration_data",
        "start_ps5",
        "start_ps4",
        "wait_offer",
        "offer_result",
        "offer_acked",
        "offer_failed",
        "signal_rejected",
        "punch_start",
        "punch_done",
        "punch_failed",
        "accept",
        "accept_failed",
        "remote_session_failed",
        "create_session",
        "recover_creation",
        "defer_creation",
        "session_snapshot",
        "session_message",
        "ps4_profile",
        "get_session",
        "delete_session",
        "send_message",
        "join_session",
    ]
    .into_iter()
    .find(|stage| {
        ["stage=", "operation="].iter().any(|key| {
            message.split_once(key).and_then(|(_, tail)| {
                tail.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
            }) == Some(*stage)
        })
    })
    .unwrap_or("engine");
    let status = ["HTTP ", "status="]
        .into_iter()
        .filter_map(|key| message.split_once(key)?.1.get(..3)?.parse::<u16>().ok())
        .find(|code| (100..600).contains(code))
        .unwrap_or(0);
    (stage, status)
}

struct PsnLogger;
impl Log for PsnLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let target = metadata.target().split("::").next().unwrap_or_default();
        if metadata.level() <= Level::Info && target == "psengine_remote" {
            return true;
        }
        if let Some((_, filter)) = SINK.get() {
            filter(metadata.level() as u8)
                && matches!(
                    target,
                    "psengine_remote"
                        | "psengine_ctrl"
                        | "psengine_takion"
                        | "psengine_stream"
                        | "psengine_discovery"
                        | "psengine_registry"
                        | "app_session"
                        | "app_psn"
                        | "psrc_mobile"
                )
        } else {
            metadata.level() <= Level::Info && target == "psengine_remote"
        }
    }
    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        if record.level() <= Level::Info && record.target().starts_with("psengine_remote") {
            eprintln!("[psn] {} {}", record.level(), message);
        }
        let Some((sink, filter)) = SINK.get() else {
            return;
        };
        if !filter(record.level() as u8) {
            return;
        }
        let Ok(target) = CString::new(record.module_path_static().unwrap_or("engine")) else {
            return;
        };
        let (stage, status) = evidence(&message);
        let stage = CString::new(stage).expect("static trace stage");
        {
            let scope = Scope::current();
            sink(
                record.level() as u8,
                target.as_ptr(),
                record.line().unwrap_or_default(),
                stage.as_ptr(),
                status,
                scope
                    .operation
                    .as_ref()
                    .map_or(std::ptr::null(), |s| s.as_ptr()),
                scope
                    .attempt
                    .as_ref()
                    .map_or(std::ptr::null(), |s| s.as_ptr()),
            );
        }
    }
    fn flush(&self) {}
}

pub(super) fn init() {
    static INIT: Once = Once::new();
    static LOGGER: PsnLogger = PsnLogger;
    INIT.call_once(|| {
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(LevelFilter::Debug);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_session::remote::{RemoteLogContext, REMOTE_LOG_CONTEXT};

    #[tokio::test]
    async fn remote_task_reports_its_own_attempt_and_safe_stage() {
        let id = "00112233-4455-6677-8899-aabbccddeeff";
        let scoped = RemoteLogContext {
            operation_id: id.into(),
            attempt_id: Some(id.into()),
        };
        let task = tokio::spawn(REMOTE_LOG_CONTEXT.scope(Some(scoped), async move {
            tokio::task::yield_now().await;
            Scope::current().remote().unwrap()
        }));
        assert_eq!(task.await.unwrap().attempt_id.as_deref(), Some(id));
        assert!(Scope::current().remote().is_none());
        assert_eq!(
            evidence("PSN stage=wait_offer status=403 secret=fixture"),
            ("wait_offer", 403)
        );
        assert_eq!(
            evidence("PSN请求失败：operation=session_snapshot cause=HTTP 503"),
            ("session_snapshot", 503)
        );
        assert_eq!(
            evidence("PSN请求失败：operation=session_message cause=timeout"),
            ("session_message", 0)
        );
        assert_eq!(
            evidence("PSN stage=unrecognized token=fixture"),
            ("engine", 0)
        );
    }
}
