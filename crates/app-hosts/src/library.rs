use crate::{HostPreferences, HostRepoError, InMemoryHostRepository};
use app_core::{HostDetail, HostKind, HostSummary, ManualHostDraft};
use std::collections::BTreeMap;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostLibrary {
    pub hosts: Vec<HostSummary>,
    pub candidates: Vec<HostSummary>,
}
impl HostLibrary {
    pub fn group(hosts: Vec<HostSummary>, preferences: &BTreeMap<String, HostPreferences>) -> Self {
        let (hosts, candidates) = hosts.into_iter().partition(|host| {
            preferences
                .get(&host.id)
                .and_then(|p| p.saved)
                .unwrap_or(host.kind != HostKind::Discovered)
        });
        Self { hosts, candidates }
    }
}

impl InMemoryHostRepository {
    pub(crate) fn group_library(&self) -> HostLibrary {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        let saved = |host: &HostDetail| {
            state
                .preferences
                .get(&host.id)
                .and_then(|p| p.saved)
                .unwrap_or(host.kind != HostKind::Discovered)
        };
        let identity = |host: &HostDetail| {
            host.registration_record
                .as_ref()
                .map(|r| &r.server_mac)
                .or_else(|| {
                    host.discovery
                        .as_ref()
                        .and_then(|d| d.protocol_data.host_id.as_ref())
                })
                .or(Some(&host.id))
                .filter(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|id| id.to_ascii_lowercase())
        };
        let known: std::collections::HashSet<_> = state
            .hosts
            .iter()
            .filter(|host| saved(host))
            .filter_map(identity)
            .collect();
        let hosts = state
            .hosts
            .iter()
            .filter(|host| saved(host) || !identity(host).is_some_and(|id| known.contains(&id)))
            .map(HostDetail::to_summary)
            .collect();
        HostLibrary::group(hosts, &state.preferences)
    }
    /// DUID 账号来自真实 PSN 查询，配对账号来自注册结果。
    pub(crate) fn validate_psn_account(
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), HostRepoError> {
        if let Some(account) = host_id
            .strip_prefix("psn-")
            .and_then(|rest| rest.split_once('-'))
            .map(|(account, _)| account)
        {
            use base64::Engine;
            let account = account
                .parse::<u64>()
                .map_err(|_| HostRepoError::InvalidDraft("PSN 账号标识无效".into()))?;
            let expected = base64::engine::general_purpose::STANDARD.encode(account.to_le_bytes());
            if record
                .target
                .as_ref()
                .and_then(|target| target.psn_account_id.as_deref())
                != Some(expected.as_str())
            {
                return Err(HostRepoError::InvalidDraft(
                    "配对账号与 PSN 主机账号需要一致".into(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn stage_manual(
        &self,
        mut draft: ManualHostDraft,
    ) -> Result<HostDetail, HostRepoError> {
        if draft.platform == app_core::HostPlatform::Unknown {
            return Err(HostRepoError::InvalidDraft("请选择主机型号".into()));
        }
        if draft.id.is_some() {
            return Err(HostRepoError::InvalidDraft(
                "添加草稿需要新的主机身份".into(),
            ));
        }
        if draft.name.trim().is_empty() {
            draft.name = match draft.platform {
                app_core::HostPlatform::Ps5 => "PlayStation 5",
                app_core::HostPlatform::Ps4 => "PlayStation 4",
                _ => return Err(HostRepoError::InvalidDraft("请选择主机型号".into())),
            }
            .into();
        }
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let canonical = app_core::HostAddress::parse(&draft.address)
            .map_err(|e| HostRepoError::InvalidDraft(e.to_string()))?;
        let mut matches = state.hosts.iter().filter(|host| {
            host.platform == draft.platform
                && host.registration_record.is_none()
                && host
                    .address
                    .as_deref()
                    .and_then(|address| app_core::HostAddress::parse(address).ok())
                    .as_ref()
                    == Some(&canonical)
        });
        if let Some(existing) = matches.next() {
            if matches.next().is_none() {
                return Ok(existing.clone());
            }
        }
        let host = self.upsert_manual_in_state(&mut state, draft)?;
        state.preferences.entry(host.id.clone()).or_default().saved = Some(false);
        Ok(host)
    }

    pub(crate) fn save_candidate(
        &self,
        id: &str,
        associate_with: Option<&str>,
    ) -> Result<HostDetail, HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let candidate = state
            .hosts
            .iter()
            .find(|h| h.id == id)
            .cloned()
            .ok_or_else(|| HostRepoError::NotFound(id.into()))?;
        if let Some(existing_id) = associate_with.filter(|existing| *existing != id) {
            if candidate.registration_record.is_some() {
                return Err(HostRepoError::InvalidDraft("已配对目标请直接保存".into()));
            }
            let existing = state
                .hosts
                .iter_mut()
                .find(|h| h.id == existing_id)
                .ok_or_else(|| HostRepoError::NotFound(existing_id.into()))?;
            let record = existing.registration_record.as_ref().ok_or_else(|| {
                HostRepoError::InvalidDraft("关联目标需要已保存的配对凭据".into())
            })?;
            if existing.platform != candidate.platform
                || candidate.platform == app_core::HostPlatform::Unknown
            {
                return Err(HostRepoError::InvalidDraft("关联主机的型号需要一致".into()));
            }
            let remote = candidate
                .id
                .strip_prefix("psn-")
                .and_then(|rest| rest.split_once('-'));
            if remote.is_some() {
                Self::validate_psn_account(&candidate.id, record)?;
            } else {
                if let Some(observation) = &candidate.discovery {
                    if observation
                        .protocol_data
                        .host_id
                        .as_ref()
                        .is_some_and(|id| {
                            id.len() == 12 && !id.eq_ignore_ascii_case(&record.server_mac)
                        })
                    {
                        return Err(HostRepoError::InvalidDraft(
                            "发现的设备身份与关联主机需要一致".into(),
                        ));
                    }
                    existing.discovery = Some(observation.clone());
                }
                if existing.address.is_none() {
                    existing.address = candidate.address.clone();
                }
            }
            let result = existing.clone();
            let preferences = state.preferences.entry(existing_id.into()).or_default();
            preferences.saved = Some(true);
            if remote.is_some() {
                preferences.psn_host_id = Some(candidate.id.clone());
            }
            for address in [result.address.as_ref(), candidate.address.as_ref()]
                .into_iter()
                .flatten()
            {
                if !preferences.direct_addresses.contains(address) {
                    preferences.direct_addresses.push(address.clone());
                }
            }
            state.hosts.retain(|h| h.id != id);
            state.preferences.remove(id);
            return Ok(result);
        }
        state.preferences.entry(id.into()).or_default().saved = Some(true);
        Ok(candidate)
    }

    pub(crate) fn discard_staged(&self, id: &str) -> Result<(), HostRepoError> {
        let mut state = self.state.write().map_err(|_| HostRepoError::Unavailable)?;
        let Some(host) = state.hosts.iter().find(|h| h.id == id) else {
            return Ok(());
        };
        // 已完成配对和已确认保存属于提交点，迟到取消保留它们。
        if state.preferences.get(id).and_then(|p| p.saved) == Some(false)
            && host.registration_record.is_none()
            && host.kind == HostKind::Manual
            && !id.starts_with("psn-")
        {
            state.hosts.retain(|h| h.id != id);
            state.preferences.remove(id);
        }
        Ok(())
    }
}
