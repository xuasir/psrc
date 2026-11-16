use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RepoState {
    pub(crate) hosts: Vec<app_core::HostDetail>,
    pub(crate) discovery_status: app_core::HostDiscoveryStatus,
}
