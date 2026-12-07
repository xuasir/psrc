use app_core::*;
use app_hosts::*;
use app_session::*;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
struct MemorySnapshot {
    bytes: Mutex<Option<Vec<u8>>>,
    fail: AtomicBool,
}
impl HostStorage for MemorySnapshot {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError> {
        Ok(self.bytes.lock().unwrap().clone())
    }
    fn store(&self, bytes: &[u8]) -> Result<(), HostRepoError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(HostRepoError::Unavailable);
        }
        *self.bytes.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}
#[derive(Default)]
struct MemoryCredentials {
    records: Mutex<HashMap<String, HostRegistrationRecord>>,
    fail: AtomicBool,
    cancel_on_write: Mutex<Option<CancellationToken>>,
}
impl RegistrationCredentialStore for MemoryCredentials {
    fn write(&self, reference: &str, record: &HostRegistrationRecord) -> Result<(), SessionError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(SessionError::Unavailable);
        }
        self.records
            .lock()
            .unwrap()
            .insert(reference.into(), record.clone());
        if let Some(token) = self.cancel_on_write.lock().unwrap().take() {
            token.cancel();
        }
        Ok(())
    }
    fn read(&self, reference: &str) -> Result<HostRegistrationRecord, SessionError> {
        self.records
            .lock()
            .unwrap()
            .get(reference)
            .cloned()
            .ok_or(SessionError::Unavailable)
    }
    fn remove(&self, reference: &str) -> Result<(), SessionError> {
        self.records.lock().unwrap().remove(reference);
        Ok(())
    }
}
fn record() -> HostRegistrationRecord {
    HostRegistrationRecord {
        target: Some(HostRegistrationTarget {
            profile: RemotePlayProtocolProfile::Ps5V1,
            registration_port: 9295,
            session_port: 9296,
            psn_account_id: None,
        }),
        credential_ref: None,
        rp_regist_key: "0123456789abcdef".into(),
        rp_key: "00112233445566778899aabbccddeeff".into(),
        rp_key_type: 5,
        server_mac: "aabbccddeeff".into(),
        server_nickname: Some("Console".into()),
        completed_at: "2026-12-04T01:00:00Z".into(),
        ap_ssid: None,
        ap_bssid: None,
        ap_key: Some("secret-ap-key".into()),
        ap_name: None,
    }
}
fn repository(storage: Arc<MemorySnapshot>) -> (Arc<PersistentHostRepository>, String) {
    let repo = Arc::new(PersistentHostRepository::load_or_empty(storage).unwrap());
    let host = repo
        .upsert_manual_host(ManualHostDraft {
            id: None,
            name: "我的主机".into(),
            address: "127.0.0.1".into(),
            platform: HostPlatform::Unknown,
            labels: vec![],
            note: None,
        })
        .unwrap();
    (repo, host.id)
}
struct Resolver(Arc<dyn HostRepository>);
impl SessionHostResolver for Resolver {
    fn resolve_host(&self, id: &str) -> Result<HostDetail, SessionError> {
        self.0
            .get_host_by_id(id)
            .map_err(|_| SessionError::Unavailable)
    }
}
struct CapturingControl {
    inner: psengine_ctrl::StatefulControlSessionEngine,
    request: Arc<Mutex<Option<SessionLaunchRequest>>>,
}
impl psengine_ctrl::ControlSessionEngine for CapturingControl {
    fn execute(
        &mut self,
        command: psengine_ctrl::ControlSessionCommand,
    ) -> Result<psengine_ctrl::ControlSessionExecutionResult, psengine_ctrl::ControlProtocolError>
    {
        if let psengine_ctrl::ControlSessionCommand::Start(request) = &command {
            *self.request.lock().unwrap() = Some(request.launch_request.clone());
        }
        self.inner.execute(command)
    }
}

#[test]
fn restart_rehydrates_credentials_and_control_receives_the_saved_identity() {
    assert_restored_session_port(9296, None, 9296);
}

#[test]
fn restart_repairs_legacy_ddp_session_ports_and_preserves_custom_targets() {
    for (saved_port, discovery_port, expected_port) in [
        (997, Some(997), 9295),
        (987, Some(987), 9295),
        (9302, Some(9302), 9295),
        (9295, Some(997), 9295),
        (9296, Some(997), 9296),
        (997, Some(9302), 997),
        (997, None, 997),
    ] {
        assert_restored_session_port(saved_port, discovery_port, expected_port);
    }
}

fn assert_restored_session_port(saved_port: u16, discovery_port: Option<u16>, expected_port: u16) {
    let storage = Arc::new(MemorySnapshot::default());
    let (repo, id) = repository(storage.clone());
    let credentials = Arc::new(MemoryCredentials::default());
    let sink = CredentialBackedRegistrationSink::new(repo.clone(), credentials.clone());
    let mut paired = record();
    paired.target.as_mut().unwrap().session_port = saved_port;
    let saved = sink.persist_registration_record(&id, &paired).unwrap();
    assert!(saved.credential_ref.is_some());
    assert!(saved.rp_key.is_empty());
    assert!(saved.rp_regist_key.is_empty());
    assert!(saved.ap_key.is_none());
    let bytes = storage.load().unwrap().unwrap();
    let json = std::str::from_utf8(&bytes).unwrap();
    assert!(!json.contains("00112233445566778899aabbccddeeff"));
    assert!(!json.contains("0123456789abcdef"));
    assert!(!json.contains("secret-ap-key"));
    if let Some(port) = discovery_port {
        let mut snapshot: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        snapshot["hosts"][0]["discovery"] = serde_json::json!({
            "source":"lan-ddp", "protocol":"00030010", "confidence":100,
            "lastDiscoveredAt":"2026-12-06T02:25:00Z", "discoveredAddress":"127.0.0.1",
            "discoveredState":"ready", "protocolData":{"hostRequestPort":port}
        });
        storage
            .store(&serde_json::to_vec(&snapshot).unwrap())
            .unwrap();
    }
    let reloaded = Arc::new(PersistentHostRepository::load_or_empty(storage).unwrap());
    let host = reloaded.get_host_by_id(&id).unwrap();
    assert_eq!(host.platform, HostPlatform::Ps5);
    assert_eq!(host.name, "我的主机");
    assert_eq!(
        host.registration_record
            .as_ref()
            .unwrap()
            .target
            .as_ref()
            .unwrap()
            .session_port,
        saved_port
    );
    let sink = CredentialBackedRegistrationSink::new(reloaded.clone(), credentials);
    let request = Arc::new(Mutex::new(None));
    let mut session = SessionService::new_with_dependencies(
        HostValidatingSessionAdapter::new(Resolver(reloaded)),
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(CapturingControl {
            inner: psengine_ctrl::StatefulControlSessionEngine::simulated(),
            request: request.clone(),
        }),
        Box::new(sink),
    );
    let result = session.connect(id).unwrap();
    assert!(result.launch_request.is_none());
    let launch = request.lock().unwrap();
    let launch = launch.as_ref().unwrap();
    assert_eq!(launch.platform, HostPlatform::Ps5);
    assert_eq!(launch.target.as_ref().unwrap().session_port, expected_port);
    assert_eq!(launch.credentials.rp_regist_key, "0123456789abcdef");
    assert_eq!(
        launch.credentials.rp_key,
        "00112233445566778899aabbccddeeff"
    );
}

#[test]
fn failed_credential_or_host_write_preserves_previous_pairing_then_replacement_retires_it() {
    let storage = Arc::new(MemorySnapshot::default());
    let (repo, id) = repository(storage.clone());
    let credentials = Arc::new(MemoryCredentials::default());
    let sink = CredentialBackedRegistrationSink::new(repo.clone(), credentials.clone());
    credentials.fail.store(true, Ordering::SeqCst);
    assert!(sink.persist_registration_record(&id, &record()).is_err());
    assert!(repo
        .get_host_by_id(&id)
        .unwrap()
        .registration_record
        .is_none());
    credentials.fail.store(false, Ordering::SeqCst);
    let old = sink.persist_registration_record(&id, &record()).unwrap();
    let before = storage.load().unwrap();
    let mut replacement = record();
    replacement.rp_key = "ffeeddccbbaa99887766554433221100".into();
    storage.fail.store(true, Ordering::SeqCst);
    assert!(sink.persist_registration_record(&id, &replacement).is_err());
    assert_eq!(
        repo.get_host_by_id(&id)
            .unwrap()
            .registration_record
            .as_ref(),
        Some(&old)
    );
    assert_eq!(storage.load().unwrap(), before);
    assert_eq!(credentials.records.lock().unwrap().len(), 1);
    storage.fail.store(false, Ordering::SeqCst);
    let saved = sink.persist_registration_record(&id, &replacement).unwrap();
    assert_ne!(saved.credential_ref, old.credential_ref);
    assert_eq!(credentials.records.lock().unwrap().len(), 1);
    assert_eq!(
        sink.resolve_registration_record(&saved).unwrap().rp_key,
        replacement.rp_key
    );
}

#[test]
fn cancellation_after_credential_write_compensates_before_host_commit() {
    let storage = Arc::new(MemorySnapshot::default());
    let (repo, id) = repository(storage.clone());
    let credentials = Arc::new(MemoryCredentials::default());
    let sink = CredentialBackedRegistrationSink::new(repo.clone(), credentials.clone());
    let old = sink.persist_registration_record(&id, &record()).unwrap();
    let before = storage.load().unwrap();
    let token = CancellationToken::default();
    *credentials.cancel_on_write.lock().unwrap() = Some(token.clone());
    assert!(matches!(
        sink.persist_registration_record_cancellable(&id, &record(), &token),
        Err(SessionError::RegistrationCancelled)
    ));
    assert_eq!(
        repo.get_host_by_id(&id)
            .unwrap()
            .registration_record
            .as_ref(),
        Some(&old)
    );
    assert_eq!(storage.load().unwrap(), before);
    assert_eq!(credentials.records.lock().unwrap().len(), 1);
}

#[test]
fn failed_persistence_is_visible_as_failed_registration() {
    let storage = Arc::new(MemorySnapshot::default());
    let (repo, id) = repository(storage);
    let credentials = Arc::new(MemoryCredentials::default());
    credentials.fail.store(true, Ordering::SeqCst);
    let mut session = SessionService::new_with_dependencies(
        HostValidatingSessionAdapter::new(Resolver(repo.clone())),
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(CredentialBackedRegistrationSink::new(
            repo.clone(),
            credentials,
        )),
    );
    session
        .start_registration_with_input(
            id.clone(),
            psengine_registry::HostPreparationInput {
                profile: Some(RemotePlayProtocolProfile::Ps5V1),
                confirmations: psengine_registry::HostPreparationConfirmations {
                    remote_play_enabled: true,
                    account_matches: true,
                    pairing_screen_open: true,
                    console_ready: true,
                },
                ..Default::default()
            },
        )
        .unwrap();
    session.submit_registration_pin("00123456".into()).unwrap();
    session
        .submit_registration_credentials("AQIDBAUGBwg=".into())
        .unwrap();
    assert!(session.finalize_registration().is_err());
    assert_eq!(
        session.snapshot().registration.phase,
        RegistrationPhase::Failed
    );
    assert_eq!(session.snapshot().phase, SessionPhase::Error);
    assert!(repo
        .get_host_by_id(&id)
        .unwrap()
        .registration_record
        .is_none());
}
