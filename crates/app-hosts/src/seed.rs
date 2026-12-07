use crate::state::RepoState;
use chrono::Utc;

pub(crate) fn seeded_state() -> RepoState {
    let now = Utc::now().to_rfc3339();
    let hosts = vec![
        app_core::HostDetail {
            id: "ps5-living-room".to_string(),
            name: "Living Room PS5".to_string(),
            address: Some("192.168.50.28".to_string()),
            kind: app_core::HostKind::Registered,
            platform: app_core::HostPlatform::Ps5,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![
                app_core::HostCapability::LocalNetwork,
                app_core::HostCapability::Wakeup,
                app_core::HostCapability::Streaming,
                app_core::HostCapability::Haptics,
            ],
            labels: vec!["home".to_string(), "primary".to_string()],
            registered_at: Some(now.clone()),
            registration_record: Some(app_core::HostRegistrationRecord {
                target: None,
                credential_ref: None,
                rp_regist_key: "00112233445566778899aabbccddeeff".to_string(),
                rp_key: "ffeeddccbbaa99887766554433221100".to_string(),
                rp_key_type: 5,
                server_mac: "aabbccddeeff".to_string(),
                server_nickname: Some("Living Room PS5".to_string()),
                completed_at: now.clone(),
                ap_ssid: None,
                ap_bssid: None,
                ap_key: None,
                ap_name: None,
            }),
            discovery: Some(app_core::HostDiscoveryObservation {
                protocol_data: app_core::HostDiscoveryProtocolData::default(),
                source: "seed".to_string(),
                protocol: Some("seed".to_string()),
                confidence: 100,
                last_discovered_at: now.clone(),
                discovered_address: "192.168.50.28".to_string(),
                discovered_state: app_core::HostConnectionState::Ready,
            }),
            last_connected_at: Some(now.clone()),
            last_seen_at: Some(now.clone()),
            note: Some("Main console".to_string()),
        },
        app_core::HostDetail {
            id: "ps4-bedroom".to_string(),
            name: "Bedroom PS4 Pro".to_string(),
            address: Some("192.168.50.31".to_string()),
            kind: app_core::HostKind::Discovered,
            platform: app_core::HostPlatform::Ps4,
            state: app_core::HostConnectionState::Standby,
            capabilities: vec![
                app_core::HostCapability::LocalNetwork,
                app_core::HostCapability::Registration,
            ],
            labels: vec!["secondary".to_string()],
            registered_at: None,
            registration_record: None,
            discovery: Some(app_core::HostDiscoveryObservation {
                protocol_data: app_core::HostDiscoveryProtocolData::default(),
                source: "seed".to_string(),
                protocol: Some("seed".to_string()),
                confidence: 100,
                last_discovered_at: now.clone(),
                discovered_address: "192.168.50.31".to_string(),
                discovered_state: app_core::HostConnectionState::Standby,
            }),
            last_connected_at: None,
            last_seen_at: Some(now.clone()),
            note: None,
        },
        app_core::HostDetail {
            id: "manual-remote".to_string(),
            name: "Manual Remote Host".to_string(),
            address: None,
            kind: app_core::HostKind::Manual,
            platform: app_core::HostPlatform::Unknown,
            state: app_core::HostConnectionState::Offline,
            capabilities: vec![app_core::HostCapability::RemoteNetwork],
            labels: vec!["manual".to_string()],
            registered_at: None,
            registration_record: None,
            discovery: None,
            last_connected_at: None,
            last_seen_at: Some(now),
            note: Some("Pending remote configuration".to_string()),
        },
    ];
    let discovery_status = app_core::HostDiscoveryStatus {
        generation: 0,
        running: true,
        last_scan_at: Some(Utc::now().to_rfc3339()),
    };

    RepoState {
        manual_sequence: 0,
        hosts,
        preferences: Default::default(),
        discovery_status,
    }
}
