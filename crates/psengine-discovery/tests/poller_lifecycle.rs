//! 未覆盖的代际／时间／取消交付分支，复用正式poller。
use app_core::{Clock, DiscoveredHostDraft, HostConnectionState, HostPlatform};
use psengine_discovery::*;
use std::{
    sync::{mpsc, Arc},
    time::Duration,
};
struct FixedClock;
impl Clock for FixedClock {
    fn now_rfc3339(&self) -> String {
        "2026-12-04T00:00:00Z".into()
    }
}
struct Scanner;
impl HostDiscoveryScanner for Scanner {
    fn scan(&self, tick: u64) -> Result<Vec<DiscoveredHostDraft>, HostDiscoveryError> {
        if tick != 0 {
            return Err(HostDiscoveryError::Network("fixture".into()));
        }
        Ok(vec![DiscoveredHostDraft {
            id: "console".into(),
            name: "PS5".into(),
            address: "127.0.0.1".into(),
            platform: HostPlatform::Ps5,
            state: HostConnectionState::Ready,
            capabilities: vec![],
            labels: vec![],
            note: None,
            seen_at: "old".into(),
            protocol_data: Default::default(),
        }])
    }
}
#[test]
fn poller_stamps_generation_time_and_delivers_scan_errors() {
    let (tx, rx) = mpsc::channel();
    let mut task = spawn_discovery_poller(
        Arc::new(Scanner),
        71,
        Duration::from_millis(2),
        Arc::new(FixedClock),
        move |r| {
            tx.send(r).unwrap();
        },
    );
    let first = rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    assert_eq!(first.generation, 71);
    assert_eq!(first.scanned_at, "2026-12-04T00:00:00Z");
    assert_eq!(first.hosts[0].seen_at, first.scanned_at);
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        Err(HostDiscoveryError::Network(_))
    ));
    task.request_stop();
    task.join().unwrap();
}
struct CancellingScanner;
impl HostDiscoveryScanner for CancellingScanner {
    fn scan(&self, _: u64) -> Result<Vec<DiscoveredHostDraft>, HostDiscoveryError> {
        panic!("使用可取消入口");
    }
    fn scan_cancellable(
        &self,
        _: u64,
        cancel: &DiscoveryCancellation,
    ) -> Result<Vec<DiscoveredHostDraft>, HostDiscoveryError> {
        cancel.cancel();
        Ok(vec![])
    }
}
#[test]
fn cancellation_after_scan_suppresses_late_snapshot() {
    let (tx, rx) = mpsc::channel();
    let mut task = spawn_discovery_poller(
        Arc::new(CancellingScanner),
        71,
        Duration::from_secs(10),
        Arc::new(FixedClock),
        move |r| {
            tx.send(r).unwrap();
        },
    );
    task.join().unwrap();
    assert!(rx.try_recv().is_err());
}
