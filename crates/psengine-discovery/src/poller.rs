use crate::{HostDiscoveryError, HostDiscoveryScanner};
use app_core::{BackgroundTask, ClockRef, DiscoveredHostDraft};
use std::{sync::Arc, time::Duration};

#[derive(Debug, Clone)]
pub struct DiscoverySnapshot {
    pub generation: u64,
    pub scanned_at: String,
    pub hosts: Vec<DiscoveredHostDraft>,
}

/// 每个 worker 固定持有一个代际和取消信号，提交时由仓储再次门控。
pub fn spawn_discovery_poller(
    scanner: Arc<dyn HostDiscoveryScanner>,
    generation: u64,
    interval: Duration,
    clock: ClockRef,
    mut deliver: impl FnMut(Result<DiscoverySnapshot, HostDiscoveryError>) + Send + 'static,
) -> BackgroundTask {
    BackgroundTask::spawn(move |cancellation| {
        let mut tick = 0_u64;
        while !cancellation.is_cancelled() {
            let result = scanner.scan_cancellable(tick, &cancellation);
            if cancellation.is_cancelled() {
                break;
            }
            deliver(result.map(|mut hosts| {
                let scanned_at = clock.now_rfc3339();
                for host in &mut hosts {
                    host.seen_at = scanned_at.clone();
                }
                DiscoverySnapshot {
                    generation,
                    hosts,
                    scanned_at,
                }
            }));
            tick = tick.saturating_add(1);
            if cancellation.wait_cancelled(interval) {
                break;
            }
        }
    })
}
