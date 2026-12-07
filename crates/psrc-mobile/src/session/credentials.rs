//! Keychain 提交确认与 PSN 刷新委托，授权数据通过有界端口传递。
use super::{packets::*, Session};
use app_core::{CancellationToken, HostDetail, HostRegistrationRecord};
use app_session::{RegistrationRecordSink, SessionError};
use psengine_remote::signaling::{CredentialsFuture, PsnCredentialProvider, PsnCredentials};
use serde_json::json;
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(super) struct MobileCredentialSink {
    pub host: Arc<Mutex<HostDetail>>,
    pub session: Weak<Session>,
}
impl RegistrationRecordSink for MobileCredentialSink {
    fn persist_registration_record(
        &self,
        host_id: &str,
        record: &HostRegistrationRecord,
    ) -> Result<HostRegistrationRecord, SessionError> {
        self.persist_registration_record_cancellable(host_id, record, &CancellationToken::default())
    }
    fn persist_registration_record_cancellable(
        &self,
        host_id: &str,
        record: &HostRegistrationRecord,
        cancellation: &CancellationToken,
    ) -> Result<HostRegistrationRecord, SessionError> {
        let session = self.session.upgrade().ok_or(SessionError::Unavailable)?;
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        *session
            .credential_ack
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(sender);
        let generation = session
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        let publish = session.packets.push(Packet::new(
            CREDENTIAL,
            generation,
            json!({"hostID":host_id,"record":record}),
            Vec::new(),
        ));
        if let Err(e) = publish {
            session
                .credential_ack
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            return Err(SessionError::RegistrationStorage(e));
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let result = loop {
            if cancellation.is_cancelled() || session.token.is_cancelled() {
                break Err(SessionError::RegistrationCancelled);
            }
            if Instant::now() >= deadline {
                break Err(SessionError::RegistrationStorage(
                    "Keychain 提交确认超时".into(),
                ));
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(true) => break Ok(()),
                Ok(false) => {
                    break Err(SessionError::RegistrationStorage(
                        "Keychain 提交失败".into(),
                    ))
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    break Err(SessionError::RegistrationStorage(
                        "Keychain 提交端口已关闭".into(),
                    ))
                }
            }
        };
        session
            .credential_ack
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        result?;
        let mut host = self.host.lock().unwrap_or_else(|e| e.into_inner());
        if host.id != host_id {
            return Err(SessionError::HostNotFound(host_id.into()));
        }
        let mut saved = record.clone();
        saved.credential_ref = None;
        host.registration_record = Some(saved.clone());
        Ok(saved)
    }
}
struct AuthorizationState {
    access: Zeroizing<String>,
    revision: u64,
}
pub(super) struct MobileAuthorization {
    account: u64,
    state: Mutex<AuthorizationState>,
    session: Weak<Session>,
}
impl MobileAuthorization {
    pub fn new(account: u64, access: String, session: Weak<Session>) -> Result<Self, String> {
        PsnCredentials::new(account, access.clone()).map_err(|_| "remote_identity")?;
        Ok(Self {
            account,
            state: Mutex::new(AuthorizationState {
                access: Zeroizing::new(access),
                revision: 0,
            }),
            session,
        })
    }
    pub fn update(&self, account: u64, access: String) -> Result<(), String> {
        if account != self.account {
            return Err("remote_identity".into());
        }
        PsnCredentials::new(account, access.clone()).map_err(|_| "remote_identity")?;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.access = Zeroizing::new(access);
        state.revision += 1;
        Ok(())
    }
}
impl PsnCredentialProvider for MobileAuthorization {
    fn credentials<'a>(
        &'a self,
        refresh: bool,
        deadline: Instant,
        token: &'a CancellationToken,
    ) -> CredentialsFuture<'a> {
        Box::pin(async move {
            if token.is_cancelled() {
                return Err(psengine_remote::RemoteError::Cancelled);
            }
            let revision = self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .revision;
            if refresh {
                let session = self
                    .session
                    .upgrade()
                    .ok_or(psengine_remote::RemoteError::Cancelled)?;
                let generation = session
                    .generation
                    .load(std::sync::atomic::Ordering::Acquire);
                session
                    .packets
                    .push(Packet::new(
                        AUTHORIZATION,
                        generation,
                        json!({"accountID":self.account.to_string(),"revision":revision}),
                        Vec::new(),
                    ))
                    .map_err(|_| psengine_remote::RemoteError::Authorization)?;
                let deadline = deadline.min(Instant::now() + Duration::from_secs(25));
                loop {
                    if token.is_cancelled() || session.token.is_cancelled() {
                        return Err(psengine_remote::RemoteError::Cancelled);
                    }
                    if self
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .revision
                        > revision
                    {
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(psengine_remote::RemoteError::Authorization);
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            PsnCredentials::new(self.account, state.access.to_string())
        })
    }
}
