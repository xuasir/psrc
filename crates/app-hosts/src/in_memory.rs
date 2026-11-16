use crate::repository::HostRepository;
use crate::state::RepoState;
use crate::{seed::seeded_state, HostRepoError};
use chrono::Utc;
use std::collections::HashSet;
use std::sync::{Arc, RwLock};

pub struct InMemoryHostRepository {
    pub(crate) state: Arc<RwLock<RepoState>>,
}

impl InMemoryHostRepository {
    pub fn seeded() -> Self {
        Self {
            state: Arc::new(RwLock::new(seeded_state())),
        }
    }

    fn next_manual_id(hosts: &[app_core::HostDetail]) -> String {
        let manual_count = hosts
            .iter()
            .filter(|host| host.kind == app_core::HostKind::Manual)
            .count();
        format!("manual-{}", manual_count + 1)
    }

    fn validate_manual_draft(draft: &app_core::ManualHostDraft) -> Result<(), HostRepoError> {
        if draft.name.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft("name is required".to_string()));
        }
        if draft.address.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft(
                "address is required".to_string(),
            ));
        }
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
        if draft.address.trim().is_empty() {
            return Err(HostRepoError::InvalidDraft(
                "discovered host address is required".to_string(),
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
        };
        if let Some(existing) = state.hosts.iter_mut().find(|host| host.id == draft.id) {
            match existing.kind {
                app_core::HostKind::Manual => {
                    existing.discovery = Some(observation);
                    existing.last_seen_at = Some(draft.seen_at);
                }
                app_core::HostKind::Registered => {
                    existing.name = draft.name;
                    existing.address = Some(draft.address);
                    existing.platform = draft.platform;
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
}

impl HostRepository for InMemoryHostRepository {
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

    fn upsert_manual_host(
        &self,
        draft: app_core::ManualHostDraft,
    ) -> Result<app_core::HostDetail, HostRepoError> {
        Self::validate_manual_draft(&draft)?;

        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let now = Utc::now().to_rfc3339();
        if let Some(id) = draft.id {
            if let Some(existing) = state.hosts.iter_mut().find(|host| host.id == id) {
                existing.name = draft.name;
                existing.address = Some(draft.address);
                existing.platform = draft.platform;
                existing.labels = draft.labels;
                existing.note = draft.note;
                existing.kind = app_core::HostKind::Manual;
                existing.last_seen_at = Some(now.clone());
                return Ok(existing.clone());
            }
            return Err(HostRepoError::NotFound(id));
        }

        let new_host = app_core::HostDetail {
            id: Self::next_manual_id(&state.hosts),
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

    fn upsert_discovered_hosts(
        &self,
        hosts: Vec<app_core::DiscoveredHostDraft>,
    ) -> Result<Vec<app_core::HostSummary>, HostRepoError> {
        for host in &hosts {
            Self::validate_discovered_draft(host)?;
        }

        let discovered_ids: HashSet<String> = hosts.iter().map(|host| host.id.clone()).collect();
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        for host in hosts {
            Self::upsert_discovered_host(&mut state, host);
        }

        for host in &mut state.hosts {
            if host.kind == app_core::HostKind::Discovered && !discovered_ids.contains(&host.id) {
                host.state = app_core::HostConnectionState::Offline;
            }
        }

        Ok(state
            .hosts
            .iter()
            .map(app_core::HostDetail::to_summary)
            .collect())
    }

    fn delete_host(&self, host_id: &str) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let prev_len = state.hosts.len();
        state.hosts.retain(|host| host.id != host_id);
        if prev_len == state.hosts.len() {
            return Err(HostRepoError::NotFound(host_id.to_string()));
        }
        Ok(())
    }

    fn update_discovery_status(
        &self,
        status: app_core::HostDiscoveryStatus,
    ) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        state.discovery_status = status;
        Ok(())
    }

    fn get_discovery_status(&self) -> app_core::HostDiscoveryStatus {
        let guard = self.state.read().map_err(|_| HostRepoError::Unavailable);
        match guard {
            Ok(state) => state.discovery_status.clone(),
            Err(_) => app_core::HostDiscoveryStatus {
                running: false,
                last_scan_at: None,
            },
        }
    }

    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let host = state
            .hosts
            .iter_mut()
            .find(|host| host.id == host_id)
            .ok_or_else(|| HostRepoError::NotFound(host_id.to_string()))?;
        host.registration_record = Some(record.clone());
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
        host.last_seen_at = Some(Utc::now().to_rfc3339());
        Ok(())
    }
}
