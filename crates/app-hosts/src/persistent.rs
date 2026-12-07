use crate::state::RepoState;
use crate::{HostRepoError, HostRepository, InMemoryHostRepository};
use app_core::{system_clock, ClockRef};
use std::sync::Arc;

/// 宿主提供快照存储，领域仓储只处理字节和状态。
pub trait HostStorage: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError>;
    fn store(&self, snapshot: &[u8]) -> Result<(), HostRepoError>;
}

pub struct PersistentHostRepository {
    storage: Arc<dyn HostStorage>,
    inner: InMemoryHostRepository,
}

impl PersistentHostRepository {
    pub fn load_or_seed(storage: Arc<dyn HostStorage>) -> Result<Self, HostRepoError> {
        Self::load_or_seed_with_clock(storage, system_clock())
    }

    pub fn load_or_seed_with_clock(
        storage: Arc<dyn HostStorage>,
        clock: ClockRef,
    ) -> Result<Self, HostRepoError> {
        Self::load_or_initialize(storage, clock, true)
    }

    pub fn load_or_empty(storage: Arc<dyn HostStorage>) -> Result<Self, HostRepoError> {
        Self::load_or_initialize(storage, system_clock(), false)
    }

    fn load_or_initialize(
        storage: Arc<dyn HostStorage>,
        clock: ClockRef,
        seed: bool,
    ) -> Result<Self, HostRepoError> {
        let inner = match storage.load()? {
            Some(bytes) => {
                let mut state: RepoState =
                    serde_json::from_slice(&bytes).map_err(|_| HostRepoError::Unavailable)?;
                state.discovery_status.running = false;
                // 电源与会话状态属于运行期事实，启动后由真实 DDP 更新。
                for host in &mut state.hosts {
                    host.state = app_core::HostConnectionState::Offline;
                }
                // 退出中断的手动草稿在启动时回收，配对提交和已保存记录保留。
                state.hosts.retain(|host| {
                    !(host.kind == app_core::HostKind::Manual
                        && !host.id.starts_with("psn-")
                        && host.registration_record.is_none()
                        && state.preferences.get(&host.id).and_then(|p| p.saved) == Some(false))
                });
                state
                    .preferences
                    .retain(|id, _| state.hosts.iter().any(|host| &host.id == id));
                InMemoryHostRepository::from_state(state, clock)
            }
            None => {
                let inner = if seed {
                    InMemoryHostRepository::seeded_with_clock(clock)
                } else {
                    InMemoryHostRepository::empty_with_clock(clock)
                };
                let state = inner.state.read().map_err(|_| HostRepoError::Unavailable)?;
                let bytes =
                    serde_json::to_vec_pretty(&*state).map_err(|_| HostRepoError::Unavailable)?;
                storage.store(&bytes)?;
                drop(state);
                inner
            }
        };
        Ok(Self { storage, inner })
    }

    fn commit<T>(
        &self,
        operation: impl FnOnce(&InMemoryHostRepository) -> Result<T, HostRepoError>,
    ) -> Result<T, HostRepoError> {
        self.commit_when(|repo| operation(repo).map(|result| (result, true)))
    }

    fn commit_when<T>(
        &self,
        operation: impl FnOnce(&InMemoryHostRepository) -> Result<(T, bool), HostRepoError>,
    ) -> Result<T, HostRepoError> {
        // 候选状态先持久化；失败时读者继续看到原状态，写者按同一锁串行提交。
        let mut current = self
            .inner
            .state
            .write()
            .map_err(|_| HostRepoError::Unavailable)?;
        let candidate =
            InMemoryHostRepository::from_state(current.clone(), Arc::clone(&self.inner.clock));
        let (result, changed) = operation(&candidate)?;
        if !changed {
            return Ok(result);
        }
        let next = candidate
            .state
            .read()
            .map_err(|_| HostRepoError::Unavailable)?;
        let bytes = serde_json::to_vec_pretty(&*next).map_err(|_| HostRepoError::Unavailable)?;
        self.storage.store(&bytes)?;
        *current = next.clone();
        Ok(result)
    }
}

impl HostRepository for PersistentHostRepository {
    fn library(&self) -> crate::HostLibrary {
        self.inner.library()
    }
    fn stage_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.commit(|repo| repo.stage_manual_host(draft))
    }
    fn save_host(
        &self,
        id: &str,
        associate_with: Option<&str>,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.commit(|repo| repo.save_host(id, associate_with))
    }
    fn discard_staged_host(&self, id: &str) -> Result<(), HostRepoError> {
        self.commit(|repo| repo.discard_staged_host(id))
    }
    fn preferences(&self) -> std::collections::BTreeMap<String, crate::HostPreferences> {
        self.inner.preferences()
    }
    fn update_preferences(
        &self,
        id: &str,
        preferences: crate::HostPreferences,
    ) -> Result<(), HostRepoError> {
        self.commit(|repo| repo.update_preferences(id, preferences))
    }
    fn upsert_remote_host(
        &self,
        id: String,
        name: String,
        platform: app_core::HostPlatform,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.commit(|repo| repo.upsert_remote_host(id, name, platform))
    }
    fn list_hosts(&self) -> Vec<app_core::HostSummary> {
        self.inner.list_hosts()
    }
    fn get_host_by_id(&self, id: &str) -> Result<app_core::HostDetail, HostRepoError> {
        self.inner.get_host_by_id(id)
    }
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.commit(|repo| repo.upsert_manual_host(draft))
    }
    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError> {
        self.commit(|repo| repo.upsert_discovered_hosts(hosts))
    }
    fn apply_discovery_snapshot(
        &self,
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: String,
    ) -> Result<bool, HostRepoError> {
        self.commit_when(|repo| {
            repo.apply_discovery_snapshot(generation, hosts, scanned_at)
                .map(|accepted| (accepted, accepted))
        })
    }
    fn delete_host(&self, id: &str) -> Result<(), HostRepoError> {
        self.commit(|repo| repo.delete_host(id))
    }
    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> Result<(), HostRepoError> {
        self.commit(|repo| repo.update_discovery_status(status))
    }
    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        self.inner.get_discovery_status()
    }
    fn persist_registration_record(
        &self,
        id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError> {
        self.commit(|repo| repo.persist_registration_record(id, record))
    }
}
