use crate::HostRepoError;

pub trait HostRepository: Send + Sync {
    fn list_hosts(&self) -> Vec<app_core::HostSummary>;
    fn get_host_by_id(&self, host_id: &str) -> Result<app_core::HostDetail, HostRepoError>;
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError>;
    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError>;
    fn delete_host(&self, host_id: &str) -> Result<(), HostRepoError>;
    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> Result<(), HostRepoError>;
    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus;
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError>;
}
