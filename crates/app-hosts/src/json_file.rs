use crate::in_memory::InMemoryHostRepository;
use crate::state::RepoState;
use crate::{HostRepoError, HostRepository};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub struct JsonFileHostRepository {
    path: PathBuf,
    inner: InMemoryHostRepository,
}

impl JsonFileHostRepository {
    pub fn load_or_seed(path: impl Into<PathBuf>) -> Result<Self, HostRepoError> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| HostRepoError::Unavailable)?;
        }

        let inner = if path.exists() {
            let buf = fs::read(&path).map_err(|_| HostRepoError::Unavailable)?;
            let state: RepoState =
                serde_json::from_slice(&buf).map_err(|_| HostRepoError::Unavailable)?;
            InMemoryHostRepository {
                state: Arc::new(RwLock::new(state)),
            }
        } else {
            let seeded = InMemoryHostRepository::seeded();
            let repo = Self {
                path: path.clone(),
                inner: seeded,
            };
            repo.persist()?;
            return Ok(repo);
        };

        Ok(Self { path, inner })
    }

    fn persist(&self) -> Result<(), HostRepoError> {
        let state = self
            .inner
            .state
            .read()
            .map_err(|_| HostRepoError::Unavailable)?;
        let bytes = serde_json::to_vec_pretty(&*state).map_err(|_| HostRepoError::Unavailable)?;
        fs::write(&self.path, bytes).map_err(|_| HostRepoError::Unavailable)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl HostRepository for JsonFileHostRepository {
    fn list_hosts(&self) -> Vec<app_core::HostSummary> {
        self.inner.list_hosts()
    }

    fn get_host_by_id(&self, host_id: &str) -> Result<app_core::HostDetail, HostRepoError> {
        self.inner.get_host_by_id(host_id)
    }

    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        let detail = self.inner.upsert_manual_host(draft)?;
        self.persist()?;
        Ok(detail)
    }

    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError> {
        let summaries = self.inner.upsert_discovered_hosts(hosts)?;
        self.persist()?;
        Ok(summaries)
    }

    fn delete_host(&self, host_id: &str) -> Result<(), HostRepoError> {
        self.inner.delete_host(host_id)?;
        self.persist()
    }

    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> Result<(), HostRepoError> {
        self.inner.update_discovery_status(status)?;
        self.persist()
    }

    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        self.inner.get_discovery_status()
    }

    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError> {
        self.inner.persist_registration_record(host_id, record)?;
        self.persist()
    }
}
