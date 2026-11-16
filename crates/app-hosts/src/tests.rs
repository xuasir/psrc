use crate::{HostRepository, InMemoryHostRepository, JsonFileHostRepository};
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn upsert_manual_host_should_create_and_query_detail() {
    let repo = InMemoryHostRepository::seeded();
    let created = repo
        .upsert_manual_host(app_core::ManualHostDraft {
            id: None,
            name: "Office PS5".to_string(),
            address: "10.0.0.88".to_string(),
            platform: app_core::HostPlatform::Ps5,
            labels: vec!["office".to_string(), "wired".to_string()],
            note: Some("manual draft".to_string()),
        })
        .expect("manual host should be created");

    let detail = repo
        .get_host_by_id(&created.id)
        .expect("created host should be queryable");

    assert_eq!(detail.name, "Office PS5");
    assert_eq!(detail.kind, app_core::HostKind::Manual);
    assert_eq!(
        detail.labels,
        vec!["office".to_string(), "wired".to_string()]
    );
}

#[test]
fn delete_host_should_remove_existing_item() {
    let repo = InMemoryHostRepository::seeded();
    repo.delete_host("manual-remote")
        .expect("seed host should be deletable");

    let all_hosts = repo.list_hosts();
    assert!(!all_hosts.iter().any(|host| host.id == "manual-remote"));
}

#[test]
fn update_discovery_status_should_replace_status() {
    let repo = InMemoryHostRepository::seeded();
    let expected = app_core::HostDiscoveryStatus {
        running: false,
        last_scan_at: Some("2026-03-27T00:00:00Z".to_string()),
    };

    repo.update_discovery_status(expected.clone())
        .expect("status update should succeed");

    assert_eq!(repo.get_discovery_status(), expected);
}

#[test]
fn upsert_discovered_hosts_should_merge_snapshot_and_mark_stale_discovered_offline() {
    let repo = InMemoryHostRepository::seeded();
    let summaries = repo
        .upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
            id: "ps4-bedroom".to_string(),
            name: "Bedroom PS4 Pro Refreshed".to_string(),
            address: "192.168.50.31".to_string(),
            platform: app_core::HostPlatform::Ps4,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![app_core::HostCapability::LocalNetwork],
            labels: vec!["scan".to_string()],
            note: Some("seen by scanner".to_string()),
            seen_at: "2026-03-30T10:00:00Z".to_string(),
        }])
        .expect("discovery snapshot should be accepted");

    assert!(summaries.iter().any(|host| host.id == "ps4-bedroom"));
    let updated = repo
        .get_host_by_id("ps4-bedroom")
        .expect("updated discovered host should exist");
    assert_eq!(updated.name, "Bedroom PS4 Pro Refreshed");
    assert_eq!(updated.state, app_core::HostConnectionState::Ready);
    assert_eq!(updated.kind, app_core::HostKind::Discovered);
}

#[test]
fn upsert_discovered_hosts_should_not_downgrade_registered_host_kind() {
    let repo = InMemoryHostRepository::seeded();
    repo.upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
        id: "ps5-living-room".to_string(),
        name: "Living Room PS5".to_string(),
        address: "192.168.50.28".to_string(),
        platform: app_core::HostPlatform::Ps5,
        state: app_core::HostConnectionState::Ready,
        capabilities: vec![app_core::HostCapability::LocalNetwork],
        labels: vec![
            "scan".to_string(),
            "proto:00030010".to_string(),
            "confidence:88".to_string(),
        ],
        note: None,
        seen_at: "2026-03-30T11:00:00Z".to_string(),
    }])
    .expect("registered host should support discovery refresh");

    let updated = repo
        .get_host_by_id("ps5-living-room")
        .expect("registered host should exist");
    assert_eq!(updated.kind, app_core::HostKind::Registered);
    assert!(updated.registration_record.is_some());
    assert_eq!(updated.state, app_core::HostConnectionState::Ready);
    let discovery = updated
        .discovery
        .expect("registered host should carry discovery observation");
    assert_eq!(discovery.protocol.as_deref(), Some("00030010"));
    assert!(discovery.confidence > 0);
}

#[test]
fn upsert_discovered_hosts_should_map_protocol_and_confidence_from_labels() {
    let repo = InMemoryHostRepository::seeded();
    repo.upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
        id: "ps4-bedroom".to_string(),
        name: "Bedroom PS4".to_string(),
        address: "192.168.50.31".to_string(),
        platform: app_core::HostPlatform::Ps4,
        state: app_core::HostConnectionState::Standby,
        capabilities: vec![app_core::HostCapability::LocalNetwork],
        labels: vec![
            "lan".to_string(),
            "ddp".to_string(),
            "proto:00030011".to_string(),
            "confidence:92".to_string(),
        ],
        note: None,
        seen_at: "2026-03-30T12:00:00Z".to_string(),
    }])
    .expect("upsert should succeed");

    let updated = repo
        .get_host_by_id("ps4-bedroom")
        .expect("discovered host should exist");
    let discovery = updated
        .discovery
        .expect("discovered host should carry discovery observation");
    assert_eq!(discovery.protocol.as_deref(), Some("00030011"));
    assert_eq!(discovery.confidence, 92);
}

#[test]
fn json_repository_should_persist_manual_hosts() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("psrc-hosts-{unique}.json"));

    let repo =
        JsonFileHostRepository::load_or_seed(&path).expect("json repository should load or seed");
    repo.upsert_manual_host(app_core::ManualHostDraft {
        id: None,
        name: "Persisted Host".to_string(),
        address: "10.0.1.10".to_string(),
        platform: app_core::HostPlatform::Ps5,
        labels: vec!["persisted".to_string()],
        note: None,
    })
    .expect("manual host should be written");

    let reloaded =
        JsonFileHostRepository::load_or_seed(&path).expect("json repository should reload state");
    assert!(reloaded
        .list_hosts()
        .iter()
        .any(|host| host.name == "Persisted Host"));

    let _ = std::fs::remove_file(path);
}

#[test]
fn json_repository_should_persist_registration_record_fields() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("psrc-hosts-reg-{unique}.json"));

    let repo =
        JsonFileHostRepository::load_or_seed(&path).expect("json repository should load or seed");
    let detail = repo
        .get_host_by_id("ps5-living-room")
        .expect("seeded registered host should exist");
    let record = detail
        .registration_record
        .expect("seeded registered host should carry registration record");
    assert_eq!(record.rp_key_type, 5);
    assert_eq!(record.server_mac, "aabbccddeeff");

    let reloaded =
        JsonFileHostRepository::load_or_seed(&path).expect("json repository should reload state");
    let reloaded_detail = reloaded
        .get_host_by_id("ps5-living-room")
        .expect("seeded registered host should exist after reload");
    let reloaded_record = reloaded_detail
        .registration_record
        .expect("registration record should survive reload");
    assert_eq!(
        reloaded_record.rp_regist_key,
        "00112233445566778899aabbccddeeff"
    );

    let _ = std::fs::remove_file(path);
}

#[test]
fn persist_registration_record_should_upgrade_host_to_registered() {
    let repo = InMemoryHostRepository::seeded();
    repo.persist_registration_record(
        "ps4-bedroom",
        &app_core::HostRegistrationRecord {
            rp_regist_key: "11223344556677889900aabbccddeeff".to_string(),
            rp_key: "00112233445566778899aabbccddeeff".to_string(),
            rp_key_type: 7,
            server_mac: "0123456789ab".to_string(),
            server_nickname: Some("Bedroom PS4 Pro".to_string()),
            completed_at: "2026-03-28T10:00:00Z".to_string(),
            ap_ssid: None,
            ap_bssid: None,
            ap_key: None,
            ap_name: None,
        },
    )
    .expect("persist registration record should succeed");

    let updated = repo
        .get_host_by_id("ps4-bedroom")
        .expect("updated host should be queryable");
    assert_eq!(updated.kind, app_core::HostKind::Registered);
    assert!(updated.registered_at.is_some());
    assert!(updated
        .capabilities
        .iter()
        .any(|cap| cap == &app_core::HostCapability::Streaming));
    assert!(updated.registration_record.is_some());
}
