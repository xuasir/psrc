use crate::{
    HostRepoError, HostRepository, HostStorage, InMemoryHostRepository, PersistentHostRepository,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
        generation: 0,
        running: false,
        last_scan_at: Some("2026-03-27T00:00:00Z".to_string()),
    };

    repo.update_discovery_status(expected.clone())
        .expect("status update should succeed");

    assert_eq!(repo.get_discovery_status().running, expected.running);
    assert_eq!(repo.get_discovery_status().generation, 1);
}

#[test]
fn upsert_discovered_hosts_should_merge_snapshot_and_mark_stale_discovered_offline() {
    let repo = InMemoryHostRepository::seeded();
    let summaries = repo
        .upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
            protocol_data: app_core::HostDiscoveryProtocolData::default(),
            id: "ps4-bedroom".to_string(),
            name: "Bedroom PS4 Pro Refreshed".to_string(),
            address: "192.168.50.31".to_string(),
            platform: app_core::HostPlatform::Ps4,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![app_core::HostCapability::LocalNetwork],
            labels: vec!["scan".to_string()],
            note: Some("seen by scanner".to_string()),
            seen_at: chrono::Utc::now().to_rfc3339(),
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
        protocol_data: app_core::HostDiscoveryProtocolData::default(),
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
        seen_at: chrono::Utc::now().to_rfc3339(),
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
        protocol_data: app_core::HostDiscoveryProtocolData::default(),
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
        seen_at: chrono::Utc::now().to_rfc3339(),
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
fn persistent_repository_should_persist_manual_hosts() {
    let storage = Arc::new(TestHostStorage::default());

    let repo = PersistentHostRepository::load_or_seed(storage.clone())
        .expect("json repository should load or seed");
    repo.upsert_manual_host(app_core::ManualHostDraft {
        id: None,
        name: "Persisted Host".to_string(),
        address: "10.0.1.10".to_string(),
        platform: app_core::HostPlatform::Ps5,
        labels: vec!["persisted".to_string()],
        note: None,
    })
    .expect("manual host should be written");

    let reloaded = PersistentHostRepository::load_or_seed(storage.clone())
        .expect("json repository should reload state");
    assert!(reloaded
        .list_hosts()
        .iter()
        .any(|host| host.name == "Persisted Host"));
}

#[test]
fn persistent_repository_should_persist_registration_record_fields() {
    let storage = Arc::new(TestHostStorage::default());

    let repo = PersistentHostRepository::load_or_seed(storage.clone())
        .expect("json repository should load or seed");
    let detail = repo
        .get_host_by_id("ps5-living-room")
        .expect("seeded registered host should exist");
    let record = detail
        .registration_record
        .expect("seeded registered host should carry registration record");
    assert_eq!(record.rp_key_type, 5);
    assert_eq!(record.server_mac, "aabbccddeeff");

    let reloaded = PersistentHostRepository::load_or_seed(storage.clone())
        .expect("json repository should reload state");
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
}

#[test]
fn persist_registration_record_should_upgrade_host_to_registered() {
    let repo = InMemoryHostRepository::seeded();
    repo.persist_registration_record(
        "ps4-bedroom",
        &app_core::HostRegistrationRecord {
            target: None,
            credential_ref: None,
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

#[derive(Default)]
struct TestHostStorage {
    bytes: Mutex<Option<Vec<u8>>>,
    fail_writes: AtomicBool,
}

impl HostStorage for TestHostStorage {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError> {
        Ok(self.bytes.lock().unwrap().clone())
    }
    fn store(&self, bytes: &[u8]) -> Result<(), HostRepoError> {
        if self.fail_writes.load(Ordering::Acquire) {
            return Err(HostRepoError::Unavailable);
        }
        *self.bytes.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}

struct FixedClock;
impl app_core::Clock for FixedClock {
    fn now_rfc3339(&self) -> String {
        "2026-12-04T01:02:03Z".to_string()
    }
}

#[test]
fn failed_storage_commit_preserves_memory_and_saved_state() {
    let storage = Arc::new(TestHostStorage::default());
    let repo =
        PersistentHostRepository::load_or_seed_with_clock(storage.clone(), Arc::new(FixedClock))
            .unwrap();
    let before = storage.load().unwrap();
    let hosts_before = repo.list_hosts();
    storage.fail_writes.store(true, Ordering::Release);
    let result = repo.upsert_manual_host(app_core::ManualHostDraft {
        id: None,
        name: "Transaction Host".to_string(),
        address: "192.168.0.5".to_string(),
        platform: app_core::HostPlatform::Ps5,
        labels: vec![],
        note: None,
    });
    assert!(matches!(result, Err(HostRepoError::Unavailable)));
    assert_eq!(repo.list_hosts(), hosts_before);
    assert_eq!(storage.load().unwrap(), before);
    storage.fail_writes.store(false, Ordering::Release);
    let host = repo
        .upsert_manual_host(app_core::ManualHostDraft {
            id: None,
            name: "Transaction Host".to_string(),
            address: "192.168.0.5".to_string(),
            platform: app_core::HostPlatform::Ps5,
            labels: vec![],
            note: None,
        })
        .unwrap();
    assert_eq!(host.last_seen_at.as_deref(), Some("2026-12-04T01:02:03Z"));
    let reloaded = PersistentHostRepository::load_or_seed(storage).unwrap();
    assert_eq!(reloaded.get_host_by_id(&host.id).unwrap().name, host.name);
}
