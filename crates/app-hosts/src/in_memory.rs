use crate::repository::HostRepository;
use crate::state::RepoState;
use crate::{seed::seeded_state, HostRepoError};
use std::collections::HashSet;
use std::sync::{Arc, RwLock};

pub struct InMemoryHostRepository {
    pub(crate) state: Arc<RwLock<RepoState>>,
    pub(crate) clock: app_core::ClockRef,
}

impl InMemoryHostRepository {
    pub fn empty() -> Self {
        Self::empty_with_clock(app_core::system_clock())
    }
    pub fn empty_with_clock(clock: app_core::ClockRef) -> Self {
        Self::from_state(
            RepoState {
                manual_sequence: 0,
                hosts: vec![],
                preferences: Default::default(),
                discovery_status: app_core::HostDiscoveryStatus {
                    running: false,
                    last_scan_at: None,
                    generation: 0,
                },
            },
            clock,
        )
    }
    pub fn seeded() -> Self {
        Self::seeded_with_clock(app_core::system_clock())
    }

    pub fn seeded_with_clock(clock: app_core::ClockRef) -> Self {
        Self::from_state(seeded_state(), clock)
    }

    pub(crate) fn from_state(state: RepoState, clock: app_core::ClockRef) -> Self {
        Self {
            state: Arc::new(RwLock::new(state)),
            clock,
        }
    }

    pub(crate) fn upsert_manual_in_state(
        &self,
        state: &mut RepoState,
        mut draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        Self::validate_manual_draft(&draft)?;
        draft.address = app_core::HostAddress::parse(&draft.address)
            .map_err(|e| HostRepoError::InvalidDraft(e.to_string()))?
            .as_str()
            .into();

        let now = self.clock.now_rfc3339();
        if let Some(id) = draft.id {
            if let Some(existing) = state.hosts.iter_mut().find(|host| host.id == id) {
                if existing.registration_record.is_some() && existing.platform != draft.platform {
                    return Err(HostRepoError::InvalidDraft(
                        "已配对主机的型号需要保持一致".into(),
                    ));
                }
                existing.name = draft.name;
                existing.address = Some(draft.address);
                existing.platform = draft.platform;
                existing.labels = draft.labels;
                existing.note = draft.note;
                if existing.registration_record.is_none() {
                    existing.kind = app_core::HostKind::Manual;
                }
                existing.last_seen_at = Some(now.clone());
                return Ok(existing.clone());
            }
            return Err(HostRepoError::NotFound(id));
        }

        let new_host = app_core::HostDetail {
            id: Self::next_manual_id(state)?,
            name: draft.name,
            address: Some(draft.address),
            kind: app_core::HostKind::Manual,
            platform: draft.platform,
            state: app_core::HostConnectionState::Offline,
            capabilities: vec![
                app_core::HostCapability::RemoteNetwork,
                app_core::HostCapability::Streaming,
            ],
            labels: draft.labels,
            registered_at: None,
            registration_record: None,
            discovery: None,
            last_connected_at: None,
            last_seen_at: Some(now),
            note: draft.note,
        };
        state.hosts.push(new_host.clone());
        Ok(new_host)
    }

    fn next_manual_id(state: &mut RepoState) -> Result<String, HostRepoError> {
        let existing = state
            .hosts
            .iter()
            .filter_map(|h| {
                h.id.strip_prefix("manual-")
                    .and_then(|id| id.parse::<u64>().ok())
            })
            .max()
            .unwrap_or(0);
        state.manual_sequence = state
            .manual_sequence
            .max(existing)
            .checked_add(1)
            .ok_or(HostRepoError::Unavailable)?;
        Ok(format!("manual-{}", state.manual_sequence))
    }

    fn validate_manual_draft(draft: &app_core::ManualHostDraft) -> Result<(), HostRepoError> {
        if draft.name.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft("name is required".to_string()));
        }
        app_core::HostAddress::parse(&draft.address)
            .map_err(|e| HostRepoError::InvalidDraft(e.to_string()))?;
        Ok(())
    }

    fn validate_discovered_draft(
        draft: &app_core::DiscoveredHostDraft,
    ) -> Result<(), HostRepoError> {
        if draft.id.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft(
                "discovered host id is required".to_string(),
            ));
        }
        if draft.name.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft(
                "discovered host name is required".to_string(),
            ));
        }
        app_core::HostAddress::parse(&draft.address)
            .map_err(|e| HostRepoError::InvalidDraft(e.to_string()))?;
        if draft.protocol_data.host_request_port == Some(0) {
            return Err(HostRepoError::InvalidDraft("发现端口需要非零值".into()));
        }
        if chrono::DateTime::parse_from_rfc3339(&draft.seen_at).is_err() {
            return Err(HostRepoError::InvalidDraft(
                "发现时间需要 RFC3339 格式".into(),
            ));
        }
        Ok(())
    }

    fn parse_discovery_protocol(labels: &[String]) -> Option<String> {
        labels
            .iter()
            .find_map(|label| label.strip_prefix("proto:").map(|value| value.to_string()))
    }

    fn parse_discovery_confidence(labels: &[String]) -> u8 {
        labels
            .iter()
            .find_map(|label| label.strip_prefix("confidence:"))
            .and_then(|value| value.parse::<u8>().ok())
            .map(|value| value.min(100))
            .unwrap_or(60)
    }

    fn upsert_discovered_host(state: &mut RepoState, draft: app_core::DiscoveredHostDraft) {
        let observation = app_core::HostDiscoveryObservation {
            source: "lan-ddp".to_string(),
            protocol: Self::parse_discovery_protocol(&draft.labels),
            confidence: Self::parse_discovery_confidence(&draft.labels),
            last_discovered_at: draft.seen_at.clone(),
            discovered_address: draft.address.clone(),
            discovered_state: draft.state.clone(),
            protocol_data: draft.protocol_data.clone(),
        };
        let device_id = draft.protocol_data.host_id.as_deref().unwrap_or(&draft.id);
        let matched_id = state
            .hosts
            .iter()
            .filter(|host| {
                host.id == draft.id
                    || host
                        .discovery
                        .as_ref()
                        .and_then(|d| d.protocol_data.host_id.as_deref())
                        == Some(device_id)
                    || host
                        .registration_record
                        .as_ref()
                        .is_some_and(|r| r.server_mac.eq_ignore_ascii_case(device_id))
            })
            .min_by_key(|host| host.registration_record.is_none())
            .map(|host| host.id.clone());
        // 手动记录保留应用 ID 和显示名；设备身份已知时优先按身份匹配。
        let matched_id = matched_id.or_else(|| {
            let address = app_core::HostAddress::parse(&draft.address).ok()?;
            let mut matches = state.hosts.iter().filter(|host| {
                host.kind == app_core::HostKind::Manual
                    && host
                        .discovery
                        .as_ref()
                        .and_then(|d| d.protocol_data.host_id.as_deref())
                        .is_none()
                    && host.registration_record.is_none()
                    && host
                        .address
                        .as_deref()
                        .and_then(|a| app_core::HostAddress::parse(a).ok())
                        .as_ref()
                        == Some(&address)
            });
            let id = matches.next()?.id.clone();
            if matches.next().is_some() {
                None
            } else {
                Some(id)
            }
        });
        if let Some(existing) =
            matched_id.and_then(|id| state.hosts.iter_mut().find(|host| host.id == id))
        {
            if existing.discovery.as_ref().is_some_and(|d| {
                chrono::DateTime::parse_from_rfc3339(&d.last_discovered_at).ok()
                    > chrono::DateTime::parse_from_rfc3339(&draft.seen_at).ok()
            }) {
                return;
            }
            match existing.kind {
                app_core::HostKind::Manual => {
                    existing.discovery = Some(observation);
                    existing.last_seen_at = Some(draft.seen_at);
                }
                app_core::HostKind::Registered => {
                    existing.name = draft.name;
                    existing.address = Some(draft.address);
                    existing.platform = draft.platform;
                    if !matches!(
                        existing.state,
                        app_core::HostConnectionState::Connecting
                            | app_core::HostConnectionState::Connected
                    ) {
                        existing.state = draft.state;
                    }
                    existing.discovery = Some(observation);
                    existing.last_seen_at = Some(draft.seen_at);
                    for capability in draft.capabilities {
                        if !existing.capabilities.iter().any(|cap| cap == &capability) {
                            existing.capabilities.push(capability);
                        }
                    }
                }
                app_core::HostKind::Discovered => {
                    existing.name = draft.name;
                    existing.address = Some(draft.address);
                    existing.platform = draft.platform;
                    existing.state = draft.state;
                    existing.capabilities = draft.capabilities;
                    existing.labels = draft.labels;
                    existing.note = draft.note;
                    existing.discovery = Some(observation);
                    existing.last_seen_at = Some(draft.seen_at);
                }
            }
            return;
        }

        state.hosts.push(app_core::HostDetail {
            id: draft.id,
            name: draft.name,
            address: Some(draft.address),
            kind: app_core::HostKind::Discovered,
            platform: draft.platform,
            state: draft.state,
            capabilities: draft.capabilities,
            labels: draft.labels,
            registered_at: None,
            registration_record: None,
            discovery: Some(observation),
            last_connected_at: None,
            last_seen_at: Some(draft.seen_at),
            note: draft.note,
        });
    }

    fn merge_discovery_snapshot(
        &self,
        state: &mut RepoState,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) {
        let discovered_ids: HashSet<String> = hosts.iter().map(|host| host.id.clone()).collect();
        for host in hosts {
            Self::upsert_discovered_host(state, host);
        }
        let now = self.clock.now_rfc3339();
        for host in &mut state.hosts {
            let observed_id = host
                .discovery
                .as_ref()
                .and_then(|d| d.protocol_data.host_id.as_ref())
                .unwrap_or(&host.id);
            if !discovered_ids.contains(observed_id)
                && host
                    .discovery
                    .as_ref()
                    .is_some_and(|d| !d.is_fresh_at(&now))
            {
                if let Some(discovery) = &mut host.discovery {
                    discovery.discovered_state = app_core::HostConnectionState::Offline;
                }
                if !matches!(
                    host.state,
                    app_core::HostConnectionState::Connecting
                        | app_core::HostConnectionState::Connected
                ) {
                    host.state = app_core::HostConnectionState::Offline;
                }
            }
        }
    }
}

impl HostRepository for InMemoryHostRepository {
    fn library(&self) -> crate::HostLibrary {
        self.group_library()
    }
    fn preferences(&self) -> std::collections::BTreeMap<String, crate::HostPreferences> {
        self.state
            .read()
            .map(|state| state.preferences.clone())
            .unwrap_or_default()
    }
    fn update_preferences(
        &self,
        host_id: &str,
        mut preferences: crate::HostPreferences,
    ) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        if !state.hosts.iter().any(|host| host.id == host_id) {
            return Err(HostRepoError::NotFound(host_id.into()));
        }
        // 保存状态与远程关联由专用事务维护，偏好编辑保留这些字段。
        if let Some(current) = state.preferences.get(host_id) {
            preferences.saved = current.saved;
            preferences.psn_host_id = current.psn_host_id.clone();
            preferences.direct_addresses = current.direct_addresses.clone();
        }
        if preferences.hidden {
            preferences.auto_connect = false;
        }
        // 唯一目标在同一仓储事务中切换，隐藏目标同时释放自动连接选择。
        if preferences.auto_connect {
            for value in state.preferences.values_mut() {
                value.auto_connect = false;
            }
        }
        state.preferences.insert(host_id.into(), preferences);
        Ok(())
    }
    fn upsert_remote_host(
        &self,
        id: String,
        name: String,
        platform: app_core::HostPlatform,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        if !id.starts_with("psn-")
            || id.len() > 160
            || name.trim().is_empty()
            || platform == app_core::HostPlatform::Unknown
        {
            return Err(HostRepoError::InvalidDraft(
                "远程主机标识、名称和平台需要有效值".into(),
            ));
        }
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let canonical = state
            .preferences
            .iter()
            .find(|(_, p)| p.psn_host_id.as_deref() == Some(&id))
            .map(|(id, _)| id.clone());
        if let Some(host) = state
            .hosts
            .iter_mut()
            .find(|host| host.id == canonical.as_deref().unwrap_or(&id))
        {
            if host.platform != platform {
                return Err(HostRepoError::InvalidDraft("远程设备平台冲突".into()));
            }
            if canonical.is_none() {
                host.name = name;
            }
            return Ok(host.clone());
        }
        let host = app_core::HostDetail {
            id,
            name,
            platform,
            address: None,
            kind: app_core::HostKind::Manual,
            state: app_core::HostConnectionState::Offline,
            capabilities: vec![
                app_core::HostCapability::RemoteNetwork,
                app_core::HostCapability::Streaming,
            ],
            labels: vec![],
            registered_at: None,
            registration_record: None,
            discovery: None,
            last_connected_at: None,
            last_seen_at: None,
            note: None,
        };
        state.preferences.entry(host.id.clone()).or_default().saved = Some(false);
        state.hosts.push(host.clone());
        Ok(host)
    }
    fn list_hosts(&self) -> Vec<app_core::HostSummary> {
        let guard = self.state.read().map_err(|_| HostRepoError::Unavailable);
        match guard {
            Ok(state) => state
                .hosts
                .iter()
                .map(app_core::HostDetail::to_summary)
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    fn get_host_by_id(&self, host_id: &str) -> Result<app_core::HostDetail, HostRepoError> {
        let state = self.state.read().map_err(|_| HostRepoError::Unavailable)?;
        state
            .hosts
            .iter()
            .find(|host| host.id == host_id)
            .cloned()
            .ok_or_else(|| HostRepoError::NotFound(host_id.to_string()))
    }

    fn stage_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.stage_manual(draft)
    }
    fn save_host(
        &self,
        id: &str,
        associate_with: Option<&str>,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        self.save_candidate(id, associate_with)
    }
    fn discard_staged_host(&self, id: &str) -> Result<(), HostRepoError> {
        self.discard_staged(id)
    }
    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        self.upsert_manual_in_state(&mut state, draft)
    }

    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError> {
        for host in &hosts {
            Self::validate_discovered_draft(host)?;
        }

        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        self.merge_discovery_snapshot(&mut state, hosts);

        Ok(state
            .hosts
            .iter()
            .map(app_core::HostDetail::to_summary)
            .collect())
    }

    fn apply_discovery_snapshot(
        &self,
        generation: u64,
        hosts: Vec<app_core::DiscoveredHostDraft>,
        scanned_at: String,
    ) -> Result<bool, HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        if !state.discovery_status.running || state.discovery_status.generation != generation {
            return Ok(false);
        }
        for host in &hosts {
            Self::validate_discovered_draft(host)?;
        }
        if chrono::DateTime::parse_from_rfc3339(&scanned_at).is_err() {
            return Err(HostRepoError::InvalidDraft(
                "扫描时间需要 RFC3339 格式".into(),
            ));
        }
        self.merge_discovery_snapshot(&mut state, hosts);
        state.discovery_status.last_scan_at = Some(scanned_at);
        Ok(true)
    }

    fn delete_host(&self, host_id: &str) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let prev_len = state.hosts.len();
        state.hosts.retain(|host| host.id != host_id);
        if prev_len == state.hosts.len() {
            return Err(HostRepoError::NotFound(host_id.to_string()));
        }
        state.preferences.remove(host_id);
        Ok(())
    }

    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        state.discovery_status = app_core::HostDiscoveryStatus {
            running: status.running,
            last_scan_at: state.discovery_status.last_scan_at.clone(),
            generation: state
                .discovery_status
                .generation
                .checked_add(1)
                .ok_or(HostRepoError::Unavailable)?,
        };
        Ok(())
    }

    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        let guard = self.state.read().map_err(|_| HostRepoError::Unavailable);
        match guard {
            Ok(state) => state.discovery_status.clone(),
            Err(_) => app_core::HostDiscoveryStatus {
                running: false,
                last_scan_at: None,
                generation: 0,
            },
        }
    }

    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError> {
        Self::validate_psn_account(host_id, record)?;
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let host = state
            .hosts
            .iter_mut()
            .find(|host| host.id == host_id)
            .ok_or_else(|| HostRepoError::NotFound(host_id.to_string()))?;
        host.registration_record = Some(record.clone());
        if let Some(target) = &record.target {
            host.platform = target.profile.platform();
        }
        if host.registered_at.is_none() {
            host.registered_at = Some(record.completed_at.clone());
        }
        host.kind = app_core::HostKind::Registered;
        if !host
            .capabilities
            .iter()
            .any(|cap| cap == &app_core::HostCapability::Streaming)
        {
            host.capabilities.push(app_core::HostCapability::Streaming);
        }
        if !host
            .capabilities
            .iter()
            .any(|cap| cap == &app_core::HostCapability::Registration)
        {
            host.capabilities
                .push(app_core::HostCapability::Registration);
        }
        host.state = app_core::HostConnectionState::Ready;
        host.last_seen_at = Some(self.clock.now_rfc3339());
        state.preferences.entry(host_id.into()).or_default().saved = Some(true);
        Ok(())
    }
}
