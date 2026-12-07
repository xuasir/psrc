use crate::mods::hosts::{HostDiscoveryEvent, HostDiscoveryEventSender};
use std::sync::Arc;
use std::time::Duration;

pub trait HostDiscoveryBridge: Send + Sync {
    fn start(&self, sender: HostDiscoveryEventSender) -> Option<app_core::BackgroundTask>;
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

impl PollingHostDiscoveryBridge {
    pub fn start_generation(
        &self,
        sender: HostDiscoveryEventSender,
        generation: u64,
    ) -> Option<app_core::BackgroundTask> {
        if !self.enabled {
            return None;
        }
        Some(psengine_discovery::spawn_discovery_poller(
            self.scanner.clone(),
            generation,
            self.interval,
            app_core::system_clock(),
            move |result| match result {
                Ok(snapshot) => {
                    let event = HostDiscoveryEvent::Snapshot {
                        generation: snapshot.generation,
                        hosts: snapshot.hosts,
                        scanned_at: Some(snapshot.scanned_at),
                    };
                    if let Err(error) = sender.send(event) {
                        log::warn!("host discovery delivery failed: {}", error);
                    }
                }
                Err(error) => {
                    log::warn!("host discovery scan failed: {}", error);
                    let _ = sender.send(HostDiscoveryEvent::Failed {
                        generation,
                        message: format!("局域网发现失败：{error}"),
                    });
                }
            },
        ))
    }
}

impl HostDiscoveryBridge for PollingHostDiscoveryBridge {
    fn start(&self, sender: HostDiscoveryEventSender) -> Option<app_core::BackgroundTask> {
        self.start_generation(sender, 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryScannerKind {
    #[cfg(test)]
    Stub,
    Lan,
    Invalid,
}

#[derive(Debug, Clone, Copy)]
pub struct ConfiguredHostDiscoveryBridge {
    pub enabled: bool,
    pub interval: Duration,
    pub scanner_kind: DiscoveryScannerKind,
}

impl ConfiguredHostDiscoveryBridge {
    pub fn from_env() -> Self {
        let enabled = std::env::var("PSRC_DISCOVERY_BRIDGE")
            .ok()
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "on" | "ON"))
            .unwrap_or(true);
        let scanner_kind = match std::env::var("PSRC_DISCOVERY_SCANNER")
            .ok()
            .unwrap_or_else(|| "lan".to_string())
            .to_ascii_lowercase()
            .as_str()
        {
            "lan" => DiscoveryScannerKind::Lan,
            _ => DiscoveryScannerKind::Invalid,
        };
        Self {
            enabled,
            interval: Duration::from_secs(3),
            scanner_kind,
        }
    }
}

impl ConfiguredHostDiscoveryBridge {
    pub fn polling_bridge(
        &self,
    ) -> Result<PollingHostDiscoveryBridge, psengine_discovery::HostDiscoveryError> {
        let scanner: Arc<dyn psengine_discovery::HostDiscoveryScanner> = match self.scanner_kind {
            #[cfg(test)]
            DiscoveryScannerKind::Stub => {
                Arc::new(psengine_discovery::StubAlternatingHostDiscoveryScanner)
            }
            DiscoveryScannerKind::Lan => {
                Arc::new(psengine_discovery::LanBroadcastHostDiscoveryScanner::new(
                    super::discovery_config::lan_discovery_config_from_env()?,
                )?)
            }
            DiscoveryScannerKind::Invalid => {
                return Err(psengine_discovery::HostDiscoveryError::InvalidConfig(
                    "PSRC_DISCOVERY_SCANNER 仅支持 lan".into(),
                ))
            }
        };
        Ok(PollingHostDiscoveryBridge::with_scanner(
            self.enabled,
            self.interval,
            scanner,
        ))
    }
}

impl HostDiscoveryBridge for ConfiguredHostDiscoveryBridge {
    fn start(&self, sender: HostDiscoveryEventSender) -> Option<app_core::BackgroundTask> {
        match self.polling_bridge() {
            Ok(bridge) => bridge.start(sender),
            Err(error) => {
                log::warn!("host discovery configuration failed: {}", error);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConfiguredHostDiscoveryBridge, DiscoveryScannerKind, HostDiscoveryBridge,
        PollingHostDiscoveryBridge,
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
        let bridge = ConfiguredHostDiscoveryBridge {
            enabled: false,
            interval: std::time::Duration::from_millis(1),
            scanner_kind: DiscoveryScannerKind::Stub,
        };
        let _task = bridge.start(sender.clone());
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
        let _task = bridge.start(sender.clone());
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
        let _task = bridge.start(sender.clone());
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
        let _task = bridge.start(sender.clone());
        std::thread::sleep(std::time::Duration::from_millis(5));
        let event = source.poll_event().expect("poll should pass");
        assert!(matches!(
            event,
            Some(HostDiscoveryEvent::Snapshot { hosts, .. }) if !hosts.is_empty()
        ));
    }
}
