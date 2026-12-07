use app_core::{BackgroundTask, BackgroundTasks, CancellationToken};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn cancellation_notifies_an_active_waiter() {
    let token = CancellationToken::default();
    let waiter_token = token.clone();
    let (ready, readiness) = mpsc::channel();
    let waiter = thread::spawn(move || {
        ready.send(()).unwrap();
        waiter_token.wait_cancelled(Duration::from_secs(10))
    });
    readiness.recv_timeout(Duration::from_secs(1)).unwrap();
    token.cancel();
    assert!(waiter.join().unwrap());
    assert!(token.wait_cancelled(Duration::ZERO));
}

#[test]
fn task_group_notifies_all_workers_before_joining() {
    let mut tasks = BackgroundTasks::default();
    let (finished, completion) = mpsc::channel();
    let second_finished = finished.clone();
    let (release, released) = mpsc::channel();
    tasks.push(Some(BackgroundTask::spawn(move |token| {
        token.wait_cancelled(Duration::from_secs(10));
        released.recv_timeout(Duration::from_secs(1)).unwrap();
        finished.send(()).unwrap();
    })));
    tasks.push(Some(BackgroundTask::spawn(move |token| {
        token.wait_cancelled(Duration::from_secs(10));
        release.send(()).unwrap();
        second_finished.send(()).unwrap();
    })));
    let start = Instant::now();
    assert!(tasks.shutdown());
    completion.recv_timeout(Duration::from_secs(1)).unwrap();
    completion.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(tasks.shutdown());
}
