use crate::{HostDiscoveryError, HostDiscoveryScanner};

#[derive(Debug, Clone, Copy)]
pub struct StubAlternatingHostDiscoveryScanner;

impl HostDiscoveryScanner for StubAlternatingHostDiscoveryScanner {
    fn scan(&self, tick: u64) -> Result<Vec<app_core::DiscoveredHostDraft>, HostDiscoveryError> {
        let now = chrono::Utc::now().to_rfc3339();
        let mut hosts = vec![
            app_core::DiscoveredHostDraft {
                protocol_data: app_core::HostDiscoveryProtocolData::default(),
                id: "ps5-living-room".to_string(),
                name: "Living Room PS5".to_string(),
                address: "192.168.50.28".to_string(),
                platform: app_core::HostPlatform::Ps5,
                state: app_core::HostConnectionState::Ready,
                capabilities: vec![
                    app_core::HostCapability::LocalNetwork,
                    app_core::HostCapability::Streaming,
                    app_core::HostCapability::Registration,
                ],
                labels: vec!["home".to_string(), "stub-scan".to_string()],
                note: Some("stub discovery scanner result".to_string()),
                seen_at: now.clone(),
            },
            app_core::DiscoveredHostDraft {
                protocol_data: app_core::HostDiscoveryProtocolData::default(),
                id: "ps4-bedroom".to_string(),
                name: "Bedroom PS4 Pro".to_string(),
                address: "192.168.50.31".to_string(),
                platform: app_core::HostPlatform::Ps4,
                state: app_core::HostConnectionState::Standby,
                capabilities: vec![
                    app_core::HostCapability::LocalNetwork,
                    app_core::HostCapability::Registration,
                ],
                labels: vec!["secondary".to_string(), "stub-scan".to_string()],
                note: Some("stub discovery scanner result".to_string()),
                seen_at: now,
            },
        ];
        if tick % 2 == 1 {
            hosts.pop();
        }
        Ok(hosts)
    }
}
