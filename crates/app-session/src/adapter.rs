use crate::SessionError;

pub trait SessionAdapter: Send + Sync {
    fn validate_registration_target(&self, host_id: &str) -> Result<(), SessionError>;
    fn validate_connection_target(&self, host_id: &str) -> Result<(), SessionError>;
}

pub trait SessionHostResolver: Send + Sync {
    fn resolve_host(&self, host_id: &str) -> Result<app_core::HostDetail, SessionError>;
}

/// 注册产物持久化端口，由上层组合注入，SessionService 仅负责编排调用。
pub trait RegistrationRecordSink: Send + Sync {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<app_core::HostRegistrationRecord, SessionError>;
    fn persist_registration_record_cancellable(
        &self,
        host_id: &str,
        record: &app_core::HostRegistrationRecord,
        cancellation: &app_core::CancellationToken,
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        if cancellation.is_cancelled() {
            return Err(SessionError::RegistrationCancelled);
        }
        self.persist_registration_record(host_id, record)
    }
    fn resolve_registration_record(
        &self,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        if record.credential_ref.is_some() {
            return Err(SessionError::Unavailable);
        }
        Ok(record.clone())
    }
}

#[derive(Default)]
pub struct NoopRegistrationRecordSink;

pub(crate) struct UnavailableRegistrationRecordSink;
impl RegistrationRecordSink for UnavailableRegistrationRecordSink {
    fn persist_registration_record(
        &self,
        _host_id: &str,
        _record: &app_core::HostRegistrationRecord,
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        Err(SessionError::RegistrationStorage(
            "需要装配凭据保存端口".into(),
        ))
    }
}

impl RegistrationRecordSink for NoopRegistrationRecordSink {
    fn persist_registration_record(
        &self,
        _host_id: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<app_core::HostRegistrationRecord, SessionError> {
        Ok(record.clone())
    }
}

pub struct HostValidatingSessionAdapter<R: SessionHostResolver> {
    resolver: R,
}

impl<R: SessionHostResolver> HostValidatingSessionAdapter<R> {
    pub fn new(resolver: R) -> Self {
        Self { resolver }
    }

    fn require_host(
        &self,
        host_id: &str,
        operation: &'static str,
    ) -> Result<app_core::HostDetail, SessionError> {
        let trimmed = host_id.trim();
        if trimmed.is_empty() {
            return Err(SessionError::InvalidOperation(format!(
                "{operation} host id is required"
            )));
        }
        self.resolver
            .resolve_host(trimmed)
            .map_err(|error| match error {
                SessionError::HostNotFound(host_id) => SessionError::HostNotFound(host_id),
                SessionError::InvalidOperation(message) => SessionError::InvalidOperation(format!(
                    "{operation} target host is invalid: {message}"
                )),
                other => other,
            })
    }

    fn has_capability(host: &app_core::HostDetail, capability: app_core::HostCapability) -> bool {
        host.capabilities.iter().any(|item| item == &capability)
    }

    fn has_valid_address(host: &app_core::HostDetail) -> bool {
        host.address
            .as_ref()
            .map(|address| !address.trim().is_empty())
            .unwrap_or(false)
    }
}

impl<R: SessionHostResolver> SessionAdapter for HostValidatingSessionAdapter<R> {
    fn validate_registration_target(&self, host_id: &str) -> Result<(), SessionError> {
        let host = self.require_host(host_id, "registration")?;
        if host.kind == app_core::HostKind::Manual && !Self::has_valid_address(&host) {
            return Err(SessionError::InvalidOperation(
                "manual host requires a valid address before registration".to_string(),
            ));
        }

        if host.kind == app_core::HostKind::Registered || host.registered_at.is_some() {
            return Err(SessionError::InvalidOperation(
                "host is already registered".to_string(),
            ));
        }

        if !Self::has_capability(&host, app_core::HostCapability::Registration) {
            return Err(SessionError::InvalidOperation(
                "host does not support registration".to_string(),
            ));
        }

        Ok(())
    }

    fn validate_connection_target(&self, host_id: &str) -> Result<(), SessionError> {
        let host = self.require_host(host_id, "connection")?;
        if !Self::has_valid_address(&host) {
            return Err(SessionError::InvalidOperation(
                "connection target requires a valid address".to_string(),
            ));
        }

        if !Self::has_capability(&host, app_core::HostCapability::Streaming) {
            return Err(SessionError::InvalidOperation(
                "host does not support streaming".to_string(),
            ));
        }

        Ok(())
    }
}

pub struct StubSessionAdapter;

impl SessionAdapter for StubSessionAdapter {
    fn validate_registration_target(&self, host_id: &str) -> Result<(), SessionError> {
        if host_id.trim().is_empty() {
            return Err(SessionError::InvalidOperation(
                "registration host id is required".to_string(),
            ));
        }
        Ok(())
    }

    fn validate_connection_target(&self, host_id: &str) -> Result<(), SessionError> {
        if host_id.trim().is_empty() {
            return Err(SessionError::InvalidOperation(
                "connection host id is required".to_string(),
            ));
        }
        Ok(())
    }
}

pub trait SessionAdapterExt: SessionAdapter {
    fn resolve_registration_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError>;

    fn resolve_connection_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError>;
}

impl<R: SessionHostResolver> SessionAdapterExt for HostValidatingSessionAdapter<R> {
    fn resolve_registration_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError> {
        self.require_host(host_id, "registration")
    }

    fn resolve_connection_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError> {
        self.require_host(host_id, "connection")
    }
}

impl SessionAdapterExt for StubSessionAdapter {
    fn resolve_registration_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError> {
        let trimmed = host_id.trim();
        if trimmed.is_empty() {
            return Err(SessionError::InvalidOperation(
                "registration host id is required".to_string(),
            ));
        }
        Ok(app_core::HostDetail {
            id: trimmed.to_string(),
            name: format!("stub-{trimmed}"),
            address: Some("127.0.0.1".to_string()),
            kind: app_core::HostKind::Discovered,
            platform: app_core::HostPlatform::Unknown,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![app_core::HostCapability::Registration],
            labels: Vec::new(),
            registered_at: None,
            registration_record: None,
            discovery: None,
            last_connected_at: None,
            last_seen_at: None,
            note: Some("stub registration target".to_string()),
        })
    }

    fn resolve_connection_target(
        &self,
        host_id: &str,
    ) -> Result<app_core::HostDetail, SessionError> {
        let trimmed = host_id.trim();
        if trimmed.is_empty() {
            return Err(SessionError::InvalidOperation(
                "connection host id is required".to_string(),
            ));
        }
        Ok(app_core::HostDetail {
            id: trimmed.to_string(),
            name: format!("stub-{trimmed}"),
            address: Some("127.0.0.1".to_string()),
            kind: app_core::HostKind::Registered,
            platform: app_core::HostPlatform::Ps5,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![app_core::HostCapability::Streaming],
            labels: Vec::new(),
            registered_at: Some("2026-03-27T00:00:00Z".to_string()),
            registration_record: Some(app_core::HostRegistrationRecord {
                target: None,
                credential_ref: None,
                rp_regist_key: "00112233445566778899aabbccddeeff".to_string(),
                rp_key: "445566778899aabbccddeeff00112233".to_string(),
                rp_key_type: 5,
                server_mac: "aabbccddeeff".to_string(),
                server_nickname: Some(format!("stub-{trimmed}")),
                completed_at: "2026-03-27T00:00:00Z".to_string(),
                ap_ssid: None,
                ap_bssid: None,
                ap_key: None,
                ap_name: None,
            }),
            discovery: None,
            last_connected_at: None,
            last_seen_at: None,
            note: Some("stub connection target".to_string()),
        })
    }
}
