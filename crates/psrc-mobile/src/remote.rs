//! 移动端仅配对适配；协议和持久创建日志复用共享实现。
use super::*;
use app_session::remote::{RemoteConnector, RemoteNetworkConfig, RemotePairingError, RemoteTarget};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_remote::signaling::{
    CredentialsFuture, Endpoints, FileCreationStore, PsnClient, PsnCredentialProvider,
    PsnCredentials,
};
use std::{path::PathBuf, sync::atomic::Ordering, time::Instant};

struct Credentials {
    account: u64,
    access: zeroize::Zeroizing<String>,
}
impl PsnCredentialProvider for Credentials {
    fn credentials<'a>(
        &'a self,
        refresh: bool,
        _: Instant,
        token: &'a CancellationToken,
    ) -> CredentialsFuture<'a> {
        Box::pin(async move {
            if token.is_cancelled() {
                return Err(psengine_remote::RemoteError::Cancelled);
            }
            // 明确 401 交回账号 Store 刷新并存入 Keychain，然后重试一次。
            if refresh {
                return Err(psengine_remote::RemoteError::Authorization);
            }
            PsnCredentials::new(self.account, self.access.to_string())
        })
    }
}
pub(super) fn account(value: &str) -> Result<u64, String> {
    let bytes: [u8; 8] = STANDARD
        .decode(value)
        .map_err(|_| "remote_identity")?
        .try_into()
        .map_err(|_| "remote_identity")?;
    let account = u64::from_le_bytes(bytes);
    if account == 0 {
        return Err("remote_identity".into());
    }
    Ok(account)
}
pub(super) fn device(value: &str) -> Result<[u8; 32], String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("remote_identity".into());
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| "remote_identity")?;
    }
    Ok(bytes)
}
pub(super) fn pair(input: &Value, op: &Operation) -> Result<Value, String> {
    let account_id = account(field(input, "account")?)?;
    let device = device(field(input, "device")?)?;
    let directory = PathBuf::from(field(input, "storageDirectory")?);
    if !directory.is_absolute() {
        return Err("invalid_input".into());
    }
    let provider = Arc::new(Credentials {
        account: account_id,
        access: zeroize::Zeroizing::new(field(input, "accessToken")?.into()),
    });
    let target = RemoteTarget {
        host_id: field(input, "hostID")?.into(),
        profile: app_core::RemotePlayProtocolProfile::Ps5V1,
        device: Some(device),
    };
    let runtime = runtime();
    let context = crate::logging::Scope::current().remote();
    let pairing = async {
        let client = Arc::new(
            PsnClient::new(account_id, provider, Endpoints::default())
                .map_err(|_| "remote_identity")?,
        );
        client
            .attach_creation_store(Arc::new(
                FileCreationStore::open(directory, account_id).map_err(|_| "remote_cleanup")?,
            ))
            .map_err(|_| "remote_cleanup")?;
        let connector = RemoteConnector::new(
            runtime.handle().clone(),
            client.clone(),
            network_config(),
        )
        .map_err(|_| "remote_failed")?;
        let artifact = connector
            .pair_only(target, &op.token, &|stage| {
                op.stage.store(stage as u8, Ordering::Relaxed)
            })
            .await
            .map_err(|error| {
                let status = match error {
                    RemotePairingError::Service(status) => Some(status),
                    RemotePairingError::Authorization => Some(401),
                    _ => None,
                };
                if let Some(failure) = client
                    .last_failure()
                    .filter(|failure| Some(failure.status) == status)
                {
                    *op.psn_failure
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()) = Some(failure);
                }
                eprintln!(
                    "[pairing] method=psn stage={} error={error:?}",
                    op.stage.load(Ordering::Relaxed)
                );
                match error {
                    RemotePairingError::Service(status) => {
                        return format!("remote_service_{status}")
                    }
                    RemotePairingError::Authorization => "authorization_rejected",
                    RemotePairingError::Identity | RemotePairingError::InvalidTarget => {
                        "remote_identity"
                    }
                    RemotePairingError::Timeout => "remote_timeout",
                    RemotePairingError::Rejected => "remote_rejected",
                    RemotePairingError::Cancelled => "cancelled",
                    RemotePairingError::Cleanup => "remote_cleanup",
                    RemotePairingError::Failed => "remote_failed",
                }
                .into()
            })?;
        serde_json::to_value(artifact).map_err(|_| "remote_failed".into())
    };
    runtime.block_on(psengine_remote::signaling::REMOTE_LOG_CONTEXT.scope(context, pairing))
}
pub(super) fn network_config() -> RemoteNetworkConfig {
    // iOS 应用默认 RLIMIT_NOFILE 软上限为 256，限制额外低 TTL 探测 socket 避免耗尽进程 FD。
    let mut config = RemoteNetworkConfig::default();
    config.holepunch.probe_sockets = 64;
    config.holepunch.max_sockets = 80;
    config
}

pub(super) fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("mobile runtime")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_identity_requires_nonzero_account_and_complete_device() {
        assert_eq!(account("AQAAAAAAAAA=").unwrap(), 1);
        assert!(account("AAAAAAAAAAA=").is_err());
        assert!(account("AQ==").is_err());
        assert_eq!(device(&"11".repeat(32)).unwrap(), [0x11; 32]);
        assert!(device(&"x".repeat(64)).is_err());
        assert!(device("11").is_err());
    }

    #[test]
    fn mobile_network_config_stays_within_ios_fd_budget() {
        let config = network_config();
        assert!(config.holepunch.validate().is_ok());
        assert!(config.holepunch.probe_sockets <= 64);
        assert!(config.holepunch.max_sockets <= 80);
    }
}
