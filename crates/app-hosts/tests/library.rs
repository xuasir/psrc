use app_core::{
    HostPlatform, HostRegistrationRecord, HostRegistrationTarget, ManualHostDraft,
    RemotePlayProtocolProfile,
};
use app_hosts::{HostRepoError, HostRepository, HostStorage, PersistentHostRepository};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

#[derive(Default)]
struct Storage {
    bytes: Mutex<Option<Vec<u8>>>,
    fail: AtomicBool,
}
impl HostStorage for Storage {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError> {
        Ok(self.bytes.lock().unwrap().clone())
    }
    fn store(&self, bytes: &[u8]) -> Result<(), HostRepoError> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(HostRepoError::Unavailable);
        }
        *self.bytes.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}
fn draft(address: &str) -> ManualHostDraft {
    ManualHostDraft {
        id: None,
        name: String::new(),
        address: address.into(),
        platform: HostPlatform::Ps5,
        labels: vec![],
        note: None,
    }
}
fn record() -> HostRegistrationRecord {
    HostRegistrationRecord {
        target: Some(HostRegistrationTarget {
            profile: RemotePlayProtocolProfile::Ps5V1,
            registration_port: 9295,
            session_port: 9295,
            psn_account_id: Some("AQAAAAAAAAA=".into()),
        }),
        credential_ref: Some("preserved-reference".into()),
        rp_regist_key: String::new(),
        rp_key: String::new(),
        rp_key_type: 1,
        server_mac: "aabbccddeeff".into(),
        server_nickname: None,
        completed_at: "2026-12-05T12:00:00Z".into(),
        ap_ssid: None,
        ap_bssid: None,
        ap_key: None,
        ap_name: None,
    }
}

#[test]
fn staging_save_cancel_and_reload_keep_only_committed_hosts() {
    let storage = Arc::new(Storage::default());
    let repo = PersistentHostRepository::load_or_empty(storage.clone()).unwrap();
    assert!(repo.stage_manual_host(draft("invalid address")).is_err());
    assert!(repo.list_hosts().is_empty());
    let host = repo.stage_manual_host(draft("CONSOLE.EXAMPLE")).unwrap();
    assert_eq!(host.name, "PlayStation 5");
    assert_eq!(host.address.as_deref(), Some("console.example"));
    assert!(repo.library().hosts.is_empty());
    storage.fail.store(true, Ordering::Relaxed);
    assert!(repo.save_host(&host.id, None).is_err());
    assert!(repo.library().hosts.is_empty());
    storage.fail.store(false, Ordering::Relaxed);
    repo.save_host(&host.id, None).unwrap();
    repo.discard_staged_host(&host.id).unwrap();
    assert_eq!(repo.library().hosts.len(), 1);
    let cancelled = repo.stage_manual_host(draft("192.0.2.12")).unwrap();
    repo.discard_staged_host(&cancelled.id).unwrap();
    assert!(repo.get_host_by_id(&cancelled.id).is_err());
    let interrupted = repo.stage_manual_host(draft("192.0.2.13")).unwrap();
    let paired = repo.stage_manual_host(draft("192.0.2.14")).unwrap();
    repo.persist_registration_record(&paired.id, &record())
        .unwrap();
    repo.discard_staged_host(&paired.id).unwrap();
    let restored = PersistentHostRepository::load_or_empty(storage).unwrap();
    assert!(restored.get_host_by_id(&interrupted.id).is_err());
    assert_eq!(restored.library().hosts.len(), 2);
    assert!(restored.library().candidates.is_empty());
}

#[test]
fn associations_preserve_credentials_addresses_and_verify_psn_account() {
    let storage = Arc::new(Storage::default());
    let repo = PersistentHostRepository::load_or_empty(storage.clone()).unwrap();
    let paired = repo.stage_manual_host(draft("192.0.2.10")).unwrap();
    repo.persist_registration_record(&paired.id, &record())
        .unwrap();
    let address = repo.stage_manual_host(draft("vpn.example")).unwrap();
    let result = repo.save_host(&address.id, Some(&paired.id)).unwrap();
    assert_eq!(result.id, paired.id);
    assert_eq!(result.address.as_deref(), Some("192.0.2.10"));
    assert_eq!(
        repo.preferences()[&paired.id].direct_addresses,
        vec!["192.0.2.10", "vpn.example"]
    );
    assert_eq!(
        result
            .registration_record
            .as_ref()
            .unwrap()
            .credential_ref
            .as_deref(),
        Some("preserved-reference")
    );
    let wrong = repo
        .upsert_remote_host("psn-2-device".into(), "PS5".into(), HostPlatform::Ps5)
        .unwrap();
    assert!(repo.save_host(&wrong.id, Some(&paired.id)).is_err());
    let remote = repo
        .upsert_remote_host("psn-1-device".into(), "PS5".into(), HostPlatform::Ps5)
        .unwrap();
    storage.fail.store(true, Ordering::Relaxed);
    assert!(repo.save_host(&remote.id, Some(&paired.id)).is_err());
    assert!(repo.get_host_by_id(&remote.id).is_ok());
    storage.fail.store(false, Ordering::Relaxed);
    repo.save_host(&remote.id, Some(&paired.id)).unwrap();
    let restored = PersistentHostRepository::load_or_empty(storage).unwrap();
    let refreshed = restored
        .upsert_remote_host("psn-1-device".into(), "PSN name".into(), HostPlatform::Ps5)
        .unwrap();
    assert_eq!(refreshed.id, paired.id);
    assert_eq!(refreshed.registration_record, result.registration_record);
    assert_eq!(restored.library().hosts.len(), 1);
}

#[test]
fn discovery_stays_a_candidate_until_saved_and_then_updates_the_same_record() {
    let storage = Arc::new(Storage::default());
    let repo = PersistentHostRepository::load_or_empty(storage.clone()).unwrap();
    let mut discovered = app_core::DiscoveredHostDraft {
        id: "aabbccddeeff".into(),
        name: "LAN PS5".into(),
        address: "192.0.2.10".into(),
        platform: HostPlatform::Ps5,
        state: app_core::HostConnectionState::Standby,
        capabilities: vec![],
        labels: vec![],
        note: None,
        seen_at: "2026-12-05T12:00:00Z".into(),
        protocol_data: app_core::HostDiscoveryProtocolData {
            host_id: Some("aabbccddeeff".into()),
            ..Default::default()
        },
    };
    repo.upsert_discovered_hosts(vec![discovered.clone()])
        .unwrap();
    assert!(repo.library().hosts.is_empty());
    assert_eq!(repo.library().candidates.len(), 1);
    assert_eq!(
        repo.stage_manual_host(draft("192.0.2.10")).unwrap().id,
        discovered.id
    );
    repo.save_host(&discovered.id, None).unwrap();
    discovered.address = "192.0.2.20".into();
    discovered.state = app_core::HostConnectionState::Ready;
    discovered.seen_at = "2026-12-05T12:01:00Z".into();
    repo.upsert_discovered_hosts(vec![discovered]).unwrap();
    assert_eq!(repo.library().hosts.len(), 1);
    assert!(repo.library().candidates.is_empty());
    assert_eq!(
        repo.library().hosts[0].address.as_deref(),
        Some("192.0.2.20")
    );
    let mut legacy = draft("console.example");
    legacy.name = "Saved manual".into();
    repo.upsert_manual_host(legacy).unwrap();
    let restored = PersistentHostRepository::load_or_empty(storage).unwrap();
    assert_eq!(restored.library().hosts.len(), 2);
    assert!(restored.library().candidates.is_empty());
}

#[test]
fn registered_identity_absorbs_discovery_and_keeps_candidates_out_of_the_library() {
    let repo = PersistentHostRepository::load_or_empty(Arc::new(Storage::default())).unwrap();
    let host = repo.stage_manual_host(draft("vpn.example")).unwrap();
    let mut discovered = app_core::DiscoveredHostDraft {
        id: "aabbccddeeff".into(),
        name: "LAN PS5".into(),
        address: "192.0.2.10".into(),
        platform: HostPlatform::Ps5,
        state: app_core::HostConnectionState::Standby,
        capabilities: vec![],
        labels: vec![],
        note: None,
        seen_at: "2026-12-05T12:00:00Z".into(),
        protocol_data: app_core::HostDiscoveryProtocolData {
            host_id: Some("aabbccddeeff".into()),
            ..Default::default()
        },
    };
    repo.upsert_discovered_hosts(vec![discovered.clone()])
        .unwrap();
    repo.persist_registration_record(&host.id, &record())
        .unwrap();
    assert_eq!(repo.library().hosts.len(), 1);
    assert!(repo.library().candidates.is_empty());
    discovered.address = "192.0.2.20".into();
    discovered.seen_at = "2026-12-05T12:01:00Z".into();
    repo.upsert_discovered_hosts(vec![discovered]).unwrap();
    assert_eq!(
        repo.get_host_by_id(&host.id).unwrap().address.as_deref(),
        Some("192.0.2.20")
    );
    assert!(repo.library().candidates.is_empty());
}
