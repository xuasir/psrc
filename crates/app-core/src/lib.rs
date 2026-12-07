mod clock;
mod host_address;
mod protocol_profile;
mod task;
pub use protocol_profile::RemotePlayProtocolProfile;

pub use clock::{system_clock, Clock, ClockRef, SystemClock};
pub use host_address::{HostAddress, HostAddressError};
pub use task::{BackgroundTask, BackgroundTasks, CancellationToken};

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
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostRegistrationRecord {
    #[serde(default)]
    pub target: Option<HostRegistrationTarget>,
    #[serde(default)]
    pub credential_ref: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rp_regist_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostRegistrationTarget {
    pub profile: RemotePlayProtocolProfile,
    pub registration_port: u16,
    pub session_port: u16,
    /// 配对实际使用的账号，用于关联 PSN 路由时校验身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psn_account_id: Option<String>,
}

impl HostRegistrationRecord {
    pub fn public_metadata(&self) -> Self {
        let mut record = self.clone();
        use zeroize::Zeroize;
        record.rp_regist_key.zeroize();
        record.rp_key.zeroize();
        if let Some(mut key) = record.ap_key.take() {
            key.zeroize();
        }
        record
    }
}
impl std::fmt::Debug for HostRegistrationRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRegistrationRecord")
            .field("credential_ref", &self.credential_ref)
            .field("server_mac", &self.server_mac)
            .finish_non_exhaustive()
    }
}
impl Drop for HostRegistrationRecord {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.rp_regist_key.zeroize();
        self.rp_key.zeroize();
        if let Some(key) = &mut self.ap_key {
            key.zeroize();
        }
    }
}

/// 会话建立所需的最小凭据材料，保持纯控制面定义。
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionCredentialMaterial {
    pub rp_regist_key: String,
    pub rp_key: String,
    pub rp_key_type: u32,
    pub server_mac: String,
}
impl std::fmt::Debug for SessionCredentialMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCredentialMaterial([REDACTED])")
    }
}
impl Drop for SessionCredentialMaterial {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.rp_regist_key.zeroize();
        self.rp_key.zeroize();
    }
}

/// 会话发起请求模型，仅表达 connect 所需控制面字段。
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    #[serde(default)]
    pub target: Option<HostRegistrationTarget>,
}

impl std::fmt::Debug for SessionLaunchRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionLaunchRequest")
            .field("host_id", &self.host_id)
            .field("credentials", &"[REDACTED]")
            .finish_non_exhaustive()
    }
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
    #[serde(default)]
    pub protocol_data: HostDiscoveryProtocolData,
}

/// DDP 事实随观察持久化，供注册选择协议及后续会话使用。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostDiscoveryProtocolData {
    pub host_id: Option<String>,
    pub status_code: Option<u16>,
    pub protocol_version: Option<String>,
    pub host_request_port: Option<u16>,
    pub system_version: Option<String>,
    pub running_app_title_id: Option<String>,
    pub running_app_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostDiscoveryStatus {
    pub running: bool,
    pub last_scan_at: Option<String>,
    #[serde(default)]
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostWakeupResult {
    pub host_id: String,
    pub submitted: bool,
    pub discovery_generation: u64,
    pub awaiting_discovery: bool,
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
    #[serde(default)]
    pub protocol_data: HostDiscoveryProtocolData,
}

pub const DISCOVERY_OBSERVATION_TTL_SECONDS: i64 = 15;

impl HostDiscoveryObservation {
    pub fn is_fresh_at(&self, now: &str) -> bool {
        let Ok(now) = chrono::DateTime::parse_from_rfc3339(now) else {
            return false;
        };
        let Ok(seen) = chrono::DateTime::parse_from_rfc3339(&self.last_discovered_at) else {
            return false;
        };
        let age = now.signed_duration_since(seen);
        age >= chrono::Duration::zero()
            && age <= chrono::Duration::seconds(DISCOVERY_OBSERVATION_TTL_SECONDS)
    }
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
    #[serde(default)]
    pub control_ready: bool,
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
    #[serde(default = "default_startup_page")]
    pub startup_page: String,
    #[serde(default)]
    pub streamer_mode: bool,
    #[serde(default = "default_keep_awake")]
    pub keep_screen_awake: bool,
    #[serde(default = "default_disconnect_action")]
    pub disconnect_action: String,
    #[serde(default = "default_suspend_action")]
    pub suspend_action: String,
}
fn default_keep_awake() -> bool {
    true
}
fn default_disconnect_action() -> String {
    "askEveryTime".into()
}
fn default_suspend_action() -> String {
    "pauseOnly".into()
}

fn default_startup_page() -> String {
    "hosts".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub level: String,
    pub scope: String,
    pub message: String,
    pub at: String,
}
