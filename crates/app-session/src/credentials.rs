//! 配对凭据与普通主机资料的补偿事务，见 docs/protocol/registration.md。
use crate::{RegistrationRecordSink, SessionError};
use app_core::HostRegistrationRecord;
use app_hosts::{HostRepoError, HostRepository};
use std::sync::Arc;

pub trait RegistrationCredentialStore: Send + Sync {
    fn write(&self, reference: &str, record: &HostRegistrationRecord) -> Result<(), SessionError>;
    fn read(&self, reference: &str) -> Result<HostRegistrationRecord, SessionError>;
    fn remove(&self, reference: &str) -> Result<(), SessionError>;
}

pub struct CredentialBackedRegistrationSink {
    repository: Arc<dyn HostRepository>,
    credentials: Arc<dyn RegistrationCredentialStore>,
}

impl CredentialBackedRegistrationSink {
    pub fn new(
        repository: Arc<dyn HostRepository>,
        credentials: Arc<dyn RegistrationCredentialStore>,
    ) -> Self {
        Self {
            repository,
            credentials,
        }
    }
}

impl RegistrationRecordSink for CredentialBackedRegistrationSink {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &HostRegistrationRecord,
    ) -> Result<HostRegistrationRecord, SessionError> {
        self.persist_registration_record_cancellable(
            host_id,
            record,
            &app_core::CancellationToken::default(),
        )
    }
    fn persist_registration_record_cancellable(
        &self,
        host_id: &str,
        record: &HostRegistrationRecord,
        cancellation: &app_core::CancellationToken,
    ) -> Result<HostRegistrationRecord, SessionError> {
        if cancellation.is_cancelled() {
            return Err(SessionError::RegistrationCancelled);
        }
        let host = self.repository.get_host_by_id(host_id).map_err(map_repo)?;
        if let Some(device_id) = host
            .discovery
            .as_ref()
            .and_then(|d| d.protocol_data.host_id.as_deref())
        {
            if device_id.len() == 12
                && device_id.bytes().all(|b| b.is_ascii_hexdigit())
                && !device_id.eq_ignore_ascii_case(&record.server_mac)
            {
                return Err(SessionError::InvalidOperation(
                    "配对返回的设备身份与发现主机冲突".into(),
                ));
            }
        }
        let mut random = [0; 16];
        getrandom::getrandom(&mut random).map_err(|_| SessionError::Unavailable)?;
        let reference: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        self.credentials
            .write(&reference, record)
            .map_err(|e| SessionError::RegistrationStorage(format!("写入系统凭据：{e}")))?;
        let mut metadata = record.public_metadata();
        metadata.credential_ref = Some(reference.clone());
        let commit = cancellation
            .commit_if_active(|| {
                self.repository
                    .persist_registration_record(host_id, &metadata)
                    .map_err(|e| SessionError::RegistrationStorage(format!("提交主机资料：{e}")))
            })
            .unwrap_or(Err(SessionError::RegistrationCancelled));
        if let Err(error) = commit {
            if self.credentials.remove(&reference).is_err() {
                log::warn!("新配对凭据补偿清理失败，主机原资料已保留");
            }
            return Err(error);
        }
        // 主机提交点之后的旧凭据清理失败保留有效新配对，交由后续维护处理。
        if let Some(old) = host
            .registration_record
            .and_then(|r| r.credential_ref.clone())
        {
            if self.credentials.remove(&old).is_err() {
                log::warn!("旧配对凭据清理失败，主机已使用新凭据");
            }
        }
        Ok(metadata)
    }
    fn resolve_registration_record(
        &self,
        record: &HostRegistrationRecord,
    ) -> Result<HostRegistrationRecord, SessionError> {
        let Some(reference) = &record.credential_ref else {
            return Ok(record.clone());
        };
        let secret = self.credentials.read(reference)?;
        if secret.server_mac != record.server_mac || secret.rp_key_type != record.rp_key_type {
            return Err(SessionError::InvalidOperation(
                "凭据身份与主机记录冲突".into(),
            ));
        }
        let mut resolved = record.clone();
        resolved.rp_regist_key = secret.rp_regist_key.clone();
        resolved.rp_key = secret.rp_key.clone();
        resolved.ap_key = secret.ap_key.clone();
        Ok(resolved)
    }
}

fn map_repo(error: HostRepoError) -> SessionError {
    match error {
        HostRepoError::NotFound(id) => SessionError::HostNotFound(id),
        HostRepoError::InvalidDraft(message) => SessionError::InvalidOperation(message),
        HostRepoError::Unavailable => SessionError::Unavailable,
    }
}
