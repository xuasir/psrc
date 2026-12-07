mod authorization;
pub mod rpc;
mod vault;
use crate::error::{AppError, AppResult};
use app_core::CancellationToken;
use app_psn::{PsnError, PsnService};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_remote::signaling::{
    CredentialsFuture, Endpoints, PsnClient, PsnCredentialProvider, PsnCredentials,
};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tauri::Manager;

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountSnapshot {
    pub signed_in: bool,
    pub authorizing: bool,
    pub account_id: Option<String>,
    pub online_id: Option<String>,
    pub expires_at: Option<u64>,
    pub devices: Vec<RemoteDevice>,
    pub error: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub host_id: String,
    pub device_id: String,
    pub name: String,
    pub remote_play_enabled: bool,
}
struct AccountState {
    saved: Option<vault::SavedAccount>,
    snapshot: AccountSnapshot,
    generation: u64,
    pending: Option<PendingAuthorization>,
}
struct PendingAuthorization {
    nonce: String,
    deadline: Instant,
    exchanging: bool,
}
struct Inner {
    state: Mutex<AccountState>,
    network: Mutex<()>,
    app: tauri::AppHandle,
    repository: Arc<dyn app_hosts::HostRepository>,
}
pub struct AccountService {
    inner: Arc<Inner>,
    client: Mutex<Option<Arc<PsnClient>>>,
}
impl AccountService {
    pub fn new(app: tauri::AppHandle, repository: Arc<dyn app_hosts::HostRepository>) -> Self {
        Self::from_loaded(app, repository, vault::load())
    }
    #[cfg(feature = "desktop-smoke")]
    pub(crate) fn signed_out_for_smoke(
        app: tauri::AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
    ) -> Self {
        Self::from_loaded(app, repository, Ok(None))
    }
    fn from_loaded(
        app: tauri::AppHandle,
        repository: Arc<dyn app_hosts::HostRepository>,
        loaded: AppResult<Option<vault::SavedAccount>>,
    ) -> Self {
        let (saved, error) = match loaded {
            Ok(saved) => (saved, None),
            Err(error) => (None, Some(error.to_string())),
        };
        let mut state = AccountState {
            saved,
            snapshot: AccountSnapshot {
                error,
                ..Default::default()
            },
            generation: 0,
            pending: None,
        };
        state.update_identity();
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(state),
                network: Mutex::new(()),
                app,
                repository,
            }),
            client: Mutex::new(None),
        }
    }
    pub fn snapshot(&self) -> AccountSnapshot {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot
            .clone()
    }
    fn publish(&self) {
        let _ =
            crate::shell::runtime_logs::event(&self.inner.app, "accountUpdated", self.snapshot());
    }
    pub fn client(self: &Arc<Self>) -> AppResult<Arc<PsnClient>> {
        let snapshot = self.snapshot();
        let value = snapshot
            .account_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParams("请登录 PSN".into()))?;
        let bytes: [u8; 8] = STANDARD
            .decode(value)
            .map_err(|_| AppError::Internal("PSN 身份无效".into()))?
            .try_into()
            .map_err(|_| AppError::Internal("PSN 身份无效".into()))?;
        let account_id = u64::from_le_bytes(bytes);
        let mut client = self.client.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = client
            .as_ref()
            .filter(|client| client.account_id() == account_id)
        {
            return Ok(existing.clone());
        }
        // 凭据端口只持有共享账号状态，客户端与服务之间形成单向所有权。
        let created = Arc::new(
            PsnClient::new(
                account_id,
                Arc::new(Provider(self.inner.clone())),
                Endpoints::default(),
            )
            .map_err(|e| AppError::Internal(e.to_string()))?,
        );
        *client = Some(created.clone());
        Ok(created)
    }
    pub async fn devices(self: &Arc<Self>) -> AppResult<AccountSnapshot> {
        let inner = self.inner.clone();
        let devices = tauri::async_runtime::spawn_blocking(move || {
            inner.query_devices(inner.repository.clone())
        })
        .await
        .map_err(|_| AppError::Internal("PSN 查询任务结束异常".into()))??;
        self.publish();
        Ok(devices)
    }
    pub fn logout(&self) -> AppResult<AccountSnapshot> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.generation += 1;
        state.pending = None;
        vault::remove()?;
        state.saved = None;
        state.snapshot = AccountSnapshot::default();
        self.client.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(state);
        self.publish();
        Ok(self.snapshot())
    }
    pub fn cancel_login(self: &Arc<Self>) -> AccountSnapshot {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.generation += 1;
        state.pending = None;
        state.snapshot.authorizing = false;
        drop(state);
        self.restore_remote();
        self.publish();
        self.snapshot()
    }
    fn restore_remote(self: &Arc<Self>) {
        if self.snapshot().signed_in {
            let state = self.inner.app.state::<crate::AppState>();
            if let Err(error) = self
                .client()
                .and_then(|client| state.session.configure_psn(client))
            {
                crate::shell::runtime_logs::record(
                    "account.restore-failed",
                    "account",
                    serde_json::json!({"code":error.code()}),
                );
            }
        }
    }
}
impl AccountState {
    fn expire_authorization(&mut self, generation: u64, now: Instant) -> bool {
        if self.generation == generation
            && self.snapshot.authorizing
            && self
                .pending
                .as_ref()
                .is_some_and(|pending| now >= pending.deadline)
        {
            self.generation += 1;
            self.pending = None;
            self.snapshot.authorizing = false;
            self.snapshot.error = Some("登录等待超时，请重新登录".into());
            return true;
        }
        false
    }
    fn update_identity(&mut self) {
        self.snapshot.signed_in = self.saved.is_some();
        self.snapshot.account_id = self.saved.as_ref().map(|a| a.identity.account_id.clone());
        self.snapshot.online_id = self.saved.as_ref().map(|a| a.identity.online_id.clone());
        self.snapshot.expires_at = self.saved.as_ref().map(|a| a.expires_at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorization_deadline_covers_exchange_and_rejects_old_generations() {
        let now = Instant::now();
        let mut state = AccountState {
            saved: None,
            snapshot: AccountSnapshot {
                authorizing: true,
                ..Default::default()
            },
            generation: 7,
            pending: Some(PendingAuthorization {
                nonce: "nonce".into(),
                deadline: now,
                exchanging: true,
            }),
        };
        assert!(!state.expire_authorization(6, now));
        assert!(state.expire_authorization(7, now));
        assert_eq!(state.generation, 8);
        assert!(!state.snapshot.authorizing);
        assert!(state.pending.is_none());
    }
}
impl Inner {
    fn credentials(&self, refresh: bool) -> Result<PsnCredentials, psengine_remote::RemoteError> {
        let _network = self.network.lock().unwrap_or_else(|e| e.into_inner());
        self.credentials_locked(refresh)
    }
    fn credentials_locked(
        &self,
        refresh: bool,
    ) -> Result<PsnCredentials, psengine_remote::RemoteError> {
        let (generation, needs_refresh, old_refresh) = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let saved = state
                .saved
                .as_ref()
                .ok_or(psengine_remote::RemoteError::Authorization)?;
            (
                state.generation,
                refresh || saved.expires_at <= unix_time() + 30,
                zeroize::Zeroizing::new(saved.tokens.refresh_token.clone()),
            )
        };
        if needs_refresh {
            let result = PsnService::new().and_then(|service| service.refresh(&old_refresh));
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return Err(psengine_remote::RemoteError::Authorization);
            }
            let tokens = match result {
                Ok(tokens) => tokens,
                Err(error) => {
                    state.snapshot.error = Some(psn_message(&error));
                    if matches!(error, PsnError::AuthorizationRejected) {
                        let _ = vault::remove();
                        state.saved = None;
                        state.update_identity();
                    }
                    let _ = crate::shell::runtime_logs::event(
                        &self.app,
                        "accountUpdated",
                        state.snapshot.clone(),
                    );
                    return Err(remote_error(error));
                }
            };
            let saved = state
                .saved
                .as_mut()
                .ok_or(psengine_remote::RemoteError::Authorization)?;
            let replacement = vault::SavedAccount {
                expires_at: unix_time().saturating_add(tokens.expires_in),
                tokens,
                identity: app_psn::Identity {
                    account_id: saved.identity.account_id.clone(),
                    online_id: saved.identity.online_id.clone(),
                },
            };
            vault::save(&replacement)
                .map_err(|_| psengine_remote::RemoteError::PsnTransport("钥匙串写入"))?;
            state.saved = Some(replacement);
            state.snapshot.error = None;
            state.update_identity();
            let _ = crate::shell::runtime_logs::event(
                &self.app,
                "accountUpdated",
                state.snapshot.clone(),
            );
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let saved = state
            .saved
            .as_ref()
            .ok_or(psengine_remote::RemoteError::Authorization)?;
        PsnCredentials::from_identity(&saved.identity, saved.tokens.access_token.clone())
    }
    fn query_devices(
        &self,
        repository: Arc<dyn app_hosts::HostRepository>,
    ) -> AppResult<AccountSnapshot> {
        let _network = self.network.lock().unwrap_or_else(|e| e.into_inner());
        let generation = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation;
        self.credentials_locked(false)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let token = self.access_token()?;
        let service = PsnService::new().map_err(|e| AppError::Internal(psn_message(&e)))?;
        let devices = match service.devices(&token) {
            Err(PsnError::AuthorizationRejected) => {
                self.credentials_locked(true)
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                service.devices(&self.access_token()?)
            }
            result => result,
        }
        .map_err(|e| AppError::Internal(psn_message(&e)))?;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation {
            return Err(AppError::InvalidParams("PSN 账号状态已更新".into()));
        }
        let account = state
            .saved
            .as_ref()
            .ok_or_else(|| AppError::InvalidParams("请登录 PSN".into()))?;
        let bytes: [u8; 8] = STANDARD
            .decode(&account.identity.account_id)
            .map_err(|_| AppError::Internal("PSN 身份无效".into()))?
            .try_into()
            .map_err(|_| AppError::Internal("PSN 身份无效".into()))?;
        let account = u64::from_le_bytes(bytes);
        let mut targets = Vec::new();
        for device in devices {
            let host_id = repository
                .upsert_remote_host(
                    format!("psn-{account}-{}", device.duid),
                    device.name.clone(),
                    app_core::HostPlatform::Ps5,
                )
                .map_err(|e| AppError::Internal(e.to_string()))?
                .id;
            targets.push(RemoteDevice {
                host_id,
                device_id: device.duid,
                name: device.name,
                remote_play_enabled: device.remote_play_enabled,
            });
        }
        state.snapshot.devices = targets;
        state.snapshot.error = None;
        let _ = crate::shell::runtime_logs::event(
            &self.app,
            crate::shell::events::HOSTS_UPDATED,
            repository.list_hosts(),
        );
        Ok(state.snapshot.clone())
    }
    fn access_token(&self) -> AppResult<zeroize::Zeroizing<String>> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Ok(zeroize::Zeroizing::new(
            state
                .saved
                .as_ref()
                .ok_or_else(|| AppError::InvalidParams("请登录 PSN".into()))?
                .tokens
                .access_token
                .clone(),
        ))
    }
}
struct Provider(Arc<Inner>);
impl PsnCredentialProvider for Provider {
    fn credentials<'a>(
        &'a self,
        refresh: bool,
        deadline: Instant,
        token: &'a CancellationToken,
    ) -> CredentialsFuture<'a> {
        let inner = self.0.clone();
        let cancellation = token.clone();
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(psengine_remote::RemoteError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(psengine_remote::RemoteError::Timeout("账号凭据"));
            }
            let credentials =
                tauri::async_runtime::spawn_blocking(move || inner.credentials(refresh))
                    .await
                    .map_err(|_| psengine_remote::RemoteError::PsnTransport("凭据任务"))??;
            if token.is_cancelled() {
                return Err(psengine_remote::RemoteError::Cancelled);
            }
            Ok(credentials)
        })
    }
}
fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn psn_message(error: &PsnError) -> String {
    match error {
        PsnError::AuthorizationRejected => "PSN 授权已失效，请重新登录".into(),
        PsnError::InvalidCallback => "PSN 登录回调校验失败，请重新登录".into(),
        PsnError::Network => "连接 Sony 服务失败，请检查网络后重试".into(),
        PsnError::RandomSource => "系统随机源不可用，请重试 PSN 登录".into(),
        PsnError::Http(code) => format!("Sony 服务返回 HTTP {code}"),
        PsnError::InvalidResponse => "Sony 服务返回的数据格式无效".into(),
    }
}
fn remote_error(error: PsnError) -> psengine_remote::RemoteError {
    match error {
        PsnError::AuthorizationRejected => psengine_remote::RemoteError::Authorization,
        PsnError::Http(code) => psengine_remote::RemoteError::Service(code),
        _ => psengine_remote::RemoteError::PsnTransport("账号刷新"),
    }
}
