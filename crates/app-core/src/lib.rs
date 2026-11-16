use serde::{Deserialize, Serialize};

/// 应用核心库的最小共享模型，作为后续 Rust 工作区扩展起点。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppIdentity {
    pub name: String,
    pub version: String,
}

impl AppIdentity {
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
        }
    }
}

/// 主机来源类型，区分发现结果、已注册主机和手动录入主机。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HostKind {
    Discovered,
    Registered,
    Manual,
}

/// 主机平台类型，后续可扩展为更细的版本枚举。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HostPlatform {
    Unknown,
    Ps4,
    Ps5,
}

/// 主机当前连接可用状态，供 UI 展示与会话逻辑参考。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HostConnectionState {
    Offline,
    Standby,
    Ready,
    Connecting,
    Connected,
}

/// 主机能力标签，用于描述当前主机已具备或可用的连接能力。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HostCapability {
    LocalNetwork,
    RemoteNetwork,
    Wakeup,
    Registration,
    Streaming,
    Microphone,
    Haptics,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub id: String,
    pub name: String,
    pub address: Option<String>,
    pub kind: HostKind,
    pub platform: HostPlatform,
    pub state: HostConnectionState,
    pub capabilities: Vec<HostCapability>,
    pub labels: Vec<String>,
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostDetail {
    pub id: String,
    pub name: String,
    pub address: Option<String>,
    pub kind: HostKind,
    pub platform: HostPlatform,
    pub state: HostConnectionState,
    pub capabilities: Vec<HostCapability>,
    pub labels: Vec<String>,
    pub registered_at: Option<String>,
    #[serde(default)]
    pub registration_record: Option<HostRegistrationRecord>,
    #[serde(default)]
    pub discovery: Option<HostDiscoveryObservation>,
    pub last_connected_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub note: Option<String>,
}

impl HostDetail {
    pub fn to_summary(&self) -> HostSummary {
        HostSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            address: self.address.clone(),
            kind: self.kind.clone(),
            platform: self.platform.clone(),
            state: self.state.clone(),
            capabilities: self.capabilities.clone(),
            labels: self.labels.clone(),
            last_seen_at: self.last_seen_at.clone(),
        }
    }
}

/// 主机注册完成后可持久化的关键产物，不包含媒体面或运行时状态。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostRegistrationRecord {
    pub rp_regist_key: String,
    pub rp_key: String,
    pub rp_key_type: u32,
    pub server_mac: String,
    pub server_nickname: Option<String>,
    pub completed_at: String,
    pub ap_ssid: Option<String>,
    pub ap_bssid: Option<String>,
    pub ap_key: Option<String>,
    pub ap_name: Option<String>,
}

/// 会话建立所需的最小凭据材料，保持纯控制面定义。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionCredentialMaterial {
    pub rp_regist_key: String,
    pub rp_key: String,
    pub rp_key_type: u32,
    pub server_mac: String,
}

/// 会话发起请求模型，仅表达 connect 所需控制面字段。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionLaunchRequest {
    pub host_id: String,
    pub host_address: String,
    pub platform: HostPlatform,
    pub credentials: SessionCredentialMaterial,
    pub server_nickname: Option<String>,
    pub ap_ssid: Option<String>,
    pub ap_bssid: Option<String>,
    pub ap_key: Option<String>,
    pub ap_name: Option<String>,
    pub created_at: String,
}

/// 手动主机输入草稿，支持新增与更新。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManualHostDraft {
    pub id: Option<String>,
    pub name: String,
    pub address: String,
    pub platform: HostPlatform,
    pub labels: Vec<String>,
    pub note: Option<String>,
}

/// 发现链路上报的主机草稿，作为“扫描结果快照”输入。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredHostDraft {
    pub id: String,
    pub name: String,
    pub address: String,
    pub platform: HostPlatform,
    pub state: HostConnectionState,
    pub capabilities: Vec<HostCapability>,
    pub labels: Vec<String>,
    pub note: Option<String>,
    pub seen_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostDiscoveryStatus {
    pub running: bool,
    pub last_scan_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostDiscoveryObservation {
    pub source: String,
    pub protocol: Option<String>,
    pub confidence: u8,
    pub last_discovered_at: String,
    pub discovered_address: String,
    pub discovered_state: HostConnectionState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SessionPhase {
    Idle,
    Discovering,
    Registering,
    Connecting,
    Authenticating,
    Streaming,
    Disconnecting,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationPhase {
    Idle,
    Preparing,
    AwaitingPin,
    SubmittingCredentials,
    Finalizing,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationSnapshot {
    pub phase: RegistrationPhase,
    pub host_id: Option<String>,
    pub updated_at: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecoverySnapshot {
    pub interrupted: bool,
    pub resume_attempt: u32,
    pub resume_attempt_limit: u32,
    pub interruption_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub phase: SessionPhase,
    pub active_host_id: Option<String>,
    pub pending_host_id: Option<String>,
    pub registration_host_id: Option<String>,
    pub registration: RegistrationSnapshot,
    pub recovery: SessionRecoverySnapshot,
    pub updated_at: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionActionResult {
    pub accepted: bool,
    pub snapshot: SessionSnapshot,
    #[serde(default)]
    pub registration_record: Option<HostRegistrationRecord>,
    #[serde(default)]
    pub launch_request: Option<SessionLaunchRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationEvent {
    pub registration: RegistrationSnapshot,
    pub session_phase: SessionPhase,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSnapshot {
    pub theme: String,
    pub language: String,
    pub window_mode: String,
    pub video_resolution: String,
    pub video_fps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub level: String,
    pub scope: String,
    pub message: String,
    pub at: String,
}
