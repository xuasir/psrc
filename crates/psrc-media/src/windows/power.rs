//! 进程级系统/显示请求由句柄持有，可随播放器在任意线程释放。
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{Power::*, Threading::*},
    },
};

pub struct AwakeGuard {
    // Power request 的寿命归句柄，使用整数保存以支持播放器跨线程回收。
    handle: usize,
}
impl AwakeGuard {
    pub fn new() -> Result<Self> {
        unsafe {
            let context = REASON_CONTEXT {
                Version: 0,
                Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
                Reason: REASON_CONTEXT_0 {
                    SimpleReasonString: windows::core::PWSTR(w!("PSRC 串流播放").0 as *mut _),
                },
            };
            let request = Self {
                handle: PowerCreateRequest(&context)?.0 as usize,
            };
            PowerSetRequest(request.native(), PowerRequestSystemRequired)?;
            PowerSetRequest(request.native(), PowerRequestDisplayRequired)?;
            Ok(request)
        }
    }
    fn native(&self) -> HANDLE {
        HANDLE(self.handle as *mut _)
    }
}
impl Drop for AwakeGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = PowerClearRequest(self.native(), PowerRequestDisplayRequired);
            let _ = PowerClearRequest(self.native(), PowerRequestSystemRequired);
            let _ = CloseHandle(self.native());
        }
    }
}
