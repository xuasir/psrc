use app_hosts::{
    HostPreferences, HostRepoError, HostRepository, HostStorage, PersistentHostRepository,
};
use std::sync::{Arc, Mutex};
#[derive(Default)]
struct MemoryStorage(Mutex<Option<Vec<u8>>>);
impl HostStorage for MemoryStorage {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn store(&self, bytes: &[u8]) -> Result<(), HostRepoError> {
        *self.0.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}
#[test]
fn preferences_keep_one_auto_target_and_survive_reload_and_delete() {
    let storage = Arc::new(MemoryStorage::default());
    let repo = PersistentHostRepository::load_or_empty(storage.clone()).unwrap();
    let mut ids = vec![];
    for (name, address) in [("PS5", "192.0.2.10"), ("PS4", "192.0.2.11")] {
        ids.push(
            repo.upsert_manual_host(app_core::ManualHostDraft {
                id: None,
                name: name.into(),
                address: address.into(),
                platform: app_core::HostPlatform::Ps5,
                labels: vec![],
                note: None,
            })
            .unwrap()
            .id,
        );
    }
    let automatic = HostPreferences {
        hidden: false,
        auto_connect: true,
        ..Default::default()
    };
    repo.update_preferences(&ids[0], automatic.clone()).unwrap();
    repo.update_preferences(&ids[1], automatic).unwrap();
    assert!(!repo.preferences()[&ids[0]].auto_connect);
    assert!(repo.preferences()[&ids[1]].auto_connect);
    repo.update_preferences(
        &ids[1],
        HostPreferences {
            hidden: true,
            auto_connect: true,
            ..Default::default()
        },
    )
    .unwrap();
    let restored = PersistentHostRepository::load_or_empty(storage).unwrap();
    assert!(restored.preferences()[&ids[1]].hidden);
    assert!(!restored.preferences()[&ids[1]].auto_connect);
    restored.delete_host(&ids[1]).unwrap();
    assert!(!restored.preferences().contains_key(&ids[1]));
    assert!(restored
        .update_preferences("missing", HostPreferences::default())
        .is_err());
}
