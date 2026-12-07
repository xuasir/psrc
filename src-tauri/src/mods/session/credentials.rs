//! 系统凭据适配，普通主机文件仅保存引用。
use app_session::{RegistrationCredentialStore, SessionError};

pub(crate) struct SystemRegistrationCredentialStore;

impl SystemRegistrationCredentialStore {
    fn entry(reference: &str) -> Result<keyring::Entry, SessionError> {
        if reference.len() != 32 || !reference.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(SessionError::InvalidOperation("凭据引用格式无效".into()));
        }
        keyring::Entry::new("app.psrc.registration", reference)
            .map_err(|_| SessionError::Unavailable)
    }
}

impl RegistrationCredentialStore for SystemRegistrationCredentialStore {
    fn write(
        &self,
        reference: &str,
        record: &app_core::HostRegistrationRecord,
    ) -> Result<(), SessionError> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(record).map_err(|_| SessionError::Unavailable)?,
        );
        Self::entry(reference)?
            .set_secret(&bytes)
            .map_err(|_| SessionError::Unavailable)
    }
    fn read(&self, reference: &str) -> Result<app_core::HostRegistrationRecord, SessionError> {
        let bytes = zeroize::Zeroizing::new(
            Self::entry(reference)?
                .get_secret()
                .map_err(|_| SessionError::Unavailable)?,
        );
        serde_json::from_slice(&bytes).map_err(|_| SessionError::Unavailable)
    }
    fn remove(&self, reference: &str) -> Result<(), SessionError> {
        match Self::entry(reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(SessionError::Unavailable),
        }
    }
}
