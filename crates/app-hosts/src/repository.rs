use crate::HostRepoError;

pub trait HostRepository: Send + Sync {
    fn library(&self) -> crate::HostLibrary {
        crate::HostLibrary::group(self.list_hosts(), &self.preferences())
    }
    fn stage_manual_host(
        &self,
        _draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        Err(HostRepoError::Unavailable)
    }
    fn save_host(
        &self,
        _host_id: &str,
        _associate_with: Option<&str>,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        Err(HostRepoError::Unavailable)
    }
    fn discard_staged_host(&self, _host_id: &str) -> Result<(), HostRepoError> {
        Err(HostRepoError::Unavailable)
    }
    fn preferences(&self) -> std::collections::BTreeMap<String, crate::HostPreferences> {
        Default::default()
    }
    fn update_preferences(
        &self,
        _host_id: &str,
        _preferences: crate::HostPreferences,
    ) -> Result<(), HostRepoError> {
        Err(HostRepoError::Unavailable)
    }
    fn list_hosts(&self) -> Vec<app_core::HostSummary>;
    fn get_host_by_id(&self, host_id: &str) -> Result<app_core::HostDetail, HostRepoError>;
    /// PSN 已验证的设备使用稳定 ID，地址由远程准备阶段取得。
    fn upsert_remote_host(
        &self,
        id: String,
        name: String,
        platform: app_core::HostPlatform,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        let _ = (id, name, platform);
        Err(HostRepoError::Unavailable)
    }
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError>;
    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError>;
    /// 同一事务中门控代际、提交观察与扫描时间；false 表示迟到或已停止的快照。
    fn apply_discovery_snapshot(
        &self,
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: String,
    ) -> Result<bool, HostRepoError>;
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
