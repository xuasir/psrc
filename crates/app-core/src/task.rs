use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Default)]
struct CancellationState {
    cancelled: AtomicBool,
    wait_lock: Mutex<()>,
    notification: Condvar,
}

#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<CancellationState>);

impl CancellationToken {
    pub fn cancel(&self) {
        let _guard = self
            .0
            .wait_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.0.cancelled.store(true, Ordering::Release);
        self.0.notification.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// 与取消通知共享提交锁；返回 None 表示提交前已取消。
    pub fn commit_if_active<T>(&self, commit: impl FnOnce() -> T) -> Option<T> {
        let _guard = self.0.wait_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            None
        } else {
            Some(commit())
        }
    }

    /// 返回是否已取消，停止通知可立即结束后台等待。
    pub fn wait_cancelled(&self, timeout: Duration) -> bool {
        let guard = self
            .0
            .wait_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _result = self
            .0
            .notification
            .wait_timeout_while(guard, timeout, |_| !self.is_cancelled())
            .unwrap_or_else(|error| error.into_inner());
        self.is_cancelled()
    }
}

pub struct BackgroundTask {
    cancellation: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl BackgroundTask {
    pub fn spawn(run: impl FnOnce(CancellationToken) + Send + 'static) -> Self {
        let cancellation = CancellationToken::default();
        let task_cancellation = cancellation.clone();
        let thread = thread::spawn(move || run(task_cancellation));
        Self {
            cancellation,
            thread: Some(thread),
        }
    }

    pub fn request_stop(&self) {
        self.cancellation.cancel();
    }

    pub fn join(&mut self) -> thread::Result<()> {
        match self.thread.take() {
            Some(handle) if handle.thread().id() != thread::current().id() => handle.join(),
            _ => Ok(()),
        }
    }
}

impl Drop for BackgroundTask {
    fn drop(&mut self) {
        self.request_stop();
        let _result = self.join();
    }
}

/// 宿主持有任务组；退出时先通知全部任务，再等待它们释放资源。
#[derive(Default)]
pub struct BackgroundTasks {
    tasks: Mutex<Vec<BackgroundTask>>,
}

impl BackgroundTasks {
    pub fn push(&mut self, task: Option<BackgroundTask>) {
        if let Some(task) = task {
            self.tasks
                .get_mut()
                .unwrap_or_else(|error| error.into_inner())
                .push(task);
        }
    }

    pub fn shutdown(&self) -> bool {
        let mut tasks = self.tasks.lock().unwrap_or_else(|error| error.into_inner());
        for task in tasks.iter() {
            task.request_stop();
        }
        let mut clean = true;
        for task in tasks.iter_mut() {
            clean &= task.join().is_ok();
        }
        clean
    }
    pub fn request_stop(&self) {
        let tasks = self.tasks.lock().unwrap_or_else(|error| error.into_inner());
        for task in tasks.iter() {
            task.request_stop();
        }
    }
}

impl Drop for BackgroundTasks {
    fn drop(&mut self) {
        let _clean = self.shutdown();
    }
}
