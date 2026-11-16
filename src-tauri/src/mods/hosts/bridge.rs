use crate::mods::hosts::{HostDiscoveryEvent, HostDiscoveryEventSender};
use chrono::Utc;
use std::sync::Arc;
use std::time::Duration;

pub trait HostDiscoveryBridge: Send + Sync {
    fn start(&self, sender: HostDiscoveryEventSender);
}

#[derive(Clone)]
pub struct PollingHostDiscoveryBridge {
    pub enabled: bool,
    pub interval: Duration,
    scanner: Arc<dyn psengine_discovery::HostDiscoveryScanner>,
}

impl PollingHostDiscoveryBridge {
    pub fn with_scanner(
        enabled: bool,
        interval: Duration,
        scanner: Arc<dyn psengine_discovery::HostDiscoveryScanner>,
    ) -> Self {
        Self {
            enabled,
            interval,
            scanner,
        }
    }
}

impl HostDiscoveryBridge for PollingHostDiscoveryBridge {
    fn start(&self, sender: HostDiscoveryEventSender) {
        if !self.enabled {
            return;
        }
        let interval = self.interval;
        let scanner = self.scanner.clone();
        std::thread::spawn(move || {
            let mut tick: u64 = 0;
            loop {
                let scanned_at = Utc::now().to_rfc3339();
                let hosts = match scanner.scan(tick) {
                    Ok(hosts) => hosts,
                    Err(error) => {
                        log::warn!("polling host discovery scan failed: {}", error);
                        std::thread::sleep(interval);
                        tick = tick.saturating_add(1);
                        continue;
                    }
                };
                let event = HostDiscoveryEvent::Snapshot {
                    hosts,
                    scanned_at: Some(scanned_at),
                };
                if let Err(error) = sender.send(event) {
                    log::warn!("polling host discovery bridge send failed: {}", error);
                    break;
                }
                tick = tick.saturating_add(1);
                std::thread::sleep(interval);
            }
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryScannerKind {
    Stub,
    Lan,
}

#[derive(Debug, Clone, Copy)]
pub struct StubHostDiscoveryBridge {
    pub enabled: bool,
    pub interval: Duration,
    pub scanner_kind: DiscoveryScannerKind,
}

impl StubHostDiscoveryBridge {
    pub fn from_env() -> Self {
        let enabled = std::env::var("PSRC_DISCOVERY_BRIDGE")
            .ok()
            .or_else(|| std::env::var("PSRC_STUB_DISCOVERY_BRIDGE").ok())
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "on" | "ON"))
            .unwrap_or(false);
        let scanner_kind = match std::env::var("PSRC_DISCOVERY_SCANNER")
            .ok()
            .unwrap_or_else(|| "stub".to_string())
            .to_ascii_lowercase()
            .as_str()
        {
            "lan" => DiscoveryScannerKind::Lan,
            _ => DiscoveryScannerKind::Stub,
        };
        Self {
            enabled,
            interval: Duration::from_secs(3),
            scanner_kind,
        }
    }
}

impl HostDiscoveryBridge for StubHostDiscoveryBridge {
    fn start(&self, sender: HostDiscoveryEventSender) {
        let scanner: Arc<dyn psengine_discovery::HostDiscoveryScanner> = match self.scanner_kind {
            DiscoveryScannerKind::Stub => {
                Arc::new(psengine_discovery::StubAlternatingHostDiscoveryScanner)
            }
            DiscoveryScannerKind::Lan => {
                Arc::new(psengine_discovery::LanBroadcastHostDiscoveryScanner::from_env())
            }
        };
        let bridge = PollingHostDiscoveryBridge::with_scanner(self.enabled, self.interval, scanner);
        bridge.start(sender);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DiscoveryScannerKind, HostDiscoveryBridge, PollingHostDiscoveryBridge,
        StubHostDiscoveryBridge,
    };
    use crate::mods::hosts::{
        create_host_discovery_event_bus, HostDiscoveryEvent, HostDiscoveryEventSource,
    };
    use psengine_discovery::HostDiscoveryScanner;
    use std::sync::Arc;

    #[derive(Clone)]
    struct FailingScanner;

    impl psengine_discovery::HostDiscoveryScanner for FailingScanner {
        fn scan(
            &self,
            _tick: u64,
        ) -> Result<Vec<app_core::DiscoveredHostDraft>, psengine_discovery::HostDiscoveryError>
        {
            Err(psengine_discovery::HostDiscoveryError::Network(
                "scanner failed".to_string(),
            ))
        }
    }

    #[test]
    fn stub_scanner_should_alternate_host_count() {
        let scanner = psengine_discovery::StubAlternatingHostDiscoveryScanner;
        let first_hosts = scanner.scan(0).expect("scan 0 should pass");
        let second_hosts = scanner.scan(1).expect("scan 1 should pass");
        assert_eq!(first_hosts.len(), 2);
        assert_eq!(second_hosts.len(), 1);
    }

    #[test]
    fn start_should_not_send_when_disabled() {
        let (mut source, sender) = create_host_discovery_event_bus();
        let bridge = StubHostDiscoveryBridge {
            enabled: false,
            interval: std::time::Duration::from_millis(1),
            scanner_kind: DiscoveryScannerKind::Stub,
        };
        bridge.start(sender.clone());
        let event = source.poll_event().expect("poll should pass");
        assert!(event.is_none());
    }

    #[test]
    fn polling_bridge_with_disabled_flag_should_not_send() {
        let (mut source, sender) = create_host_discovery_event_bus();
        let bridge = PollingHostDiscoveryBridge::with_scanner(
            false,
            std::time::Duration::from_millis(1),
            Arc::new(psengine_discovery::StubAlternatingHostDiscoveryScanner),
        );
        bridge.start(sender.clone());
        let event = source.poll_event().expect("poll should pass");
        assert!(event.is_none());
    }

    #[test]
    fn polling_bridge_with_failing_scanner_should_not_emit_invalid_event() {
        let (mut source, sender) = create_host_discovery_event_bus();
        let bridge = PollingHostDiscoveryBridge::with_scanner(
            true,
            std::time::Duration::from_millis(1),
            Arc::new(FailingScanner),
        );
        bridge.start(sender.clone());
        std::thread::sleep(std::time::Duration::from_millis(5));
        let event = source.poll_event().expect("poll should pass");
        assert!(event.is_none());
    }

    #[test]
    fn polling_bridge_should_emit_snapshot_event_with_hosts() {
        let (mut source, sender) = create_host_discovery_event_bus();
        let bridge = PollingHostDiscoveryBridge::with_scanner(
            true,
            std::time::Duration::from_millis(1),
            Arc::new(psengine_discovery::StubAlternatingHostDiscoveryScanner),
        );
        bridge.start(sender.clone());
        std::thread::sleep(std::time::Duration::from_millis(5));
        let event = source.poll_event().expect("poll should pass");
        assert!(matches!(
            event,
            Some(HostDiscoveryEvent::Snapshot { hosts, .. }) if !hosts.is_empty()
        ));
    }
}
