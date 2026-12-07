use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct HostPreferences {
    pub hidden: bool,
    pub auto_connect: bool,
    /// 缺省值兼容历史手动/注册主机；发现候选经确认后进入主机库。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub psn_host_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub direct_addresses: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RepoState {
    #[serde(default)]
    pub(crate) manual_sequence: u64,
    pub(crate) hosts: Vec<app_core::HostDetail>,
    pub(crate) discovery_status: app_core::HostDiscoveryStatus,
    #[serde(default)]
    pub(crate) preferences: std::collections::BTreeMap<String, HostPreferences>,
}
