//! 远程自动配对复用共享控制端口注册、创建日志与系统凭据事务。
use super::service::SessionService;
use crate::error::{AppError, AppResult};
use app_session::{
    remote::{
        RemoteConnector, RemoteNetworkConfig, RemotePairingError, RemotePairingStage, RemoteTarget,
    },
    RegistrationRecordSink,
};
use std::sync::Arc;
use tauri::Emitter;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePairingSnapshot {
    pub host_id: String,
    pub stage: String,
    pub message: Option<String>,
}
impl SessionService {
    pub(crate) fn remote_pairing_active(&self) -> bool {
        self.remote_pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
    pub(crate) fn cancel_remote_pairing(&self) {
        if let Some(token) = self
            .remote_pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            token.cancel();
        }
    }
    fn publish_pairing(&self, host_id: &str, stage: &str, message: Option<String>) {
        let snapshot = RemotePairingSnapshot {
            host_id: host_id.into(),
            stage: stage.into(),
            message,
        };
        *self
            .remote_pairing_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(snapshot.clone());
        let _ =
            crate::shell::runtime_logs::event(&self.app_handle, "remotePairingUpdated", snapshot);
    }
    pub(crate) async fn pair_remote(
        &self,
        host_id: String,
        device_id: String,
        client: Arc<psengine_remote::signaling::PsnClient>,
    ) -> AppResult<()> {
        let token = app_core::CancellationToken::default();
        {
            let mut active = self
                .remote_pairing
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if active.is_some() {
                return Err(AppError::InvalidParams("自动配对正在进行".into()));
            }
            *active = Some(token.clone());
        }
        let _guard = PairingGuard(self);
        self.publish_pairing(&host_id, "opening", None);
        let result: AppResult<()> = async {
            let _operation = self.player.operation.lock().await;
            if self.player.is_active()
                || self
                    .player
                    .closing
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                return Err(AppError::InvalidParams("请结束串流后自动配对".into()));
            }
            let host = self
                .repository
                .get_host_by_id(&host_id)
                .map_err(|_| AppError::NotFound(host_id.clone()))?;
            if host.platform != app_core::HostPlatform::Ps5 {
                return Err(AppError::InvalidParams("自动远程配对支持 PS5".into()));
            }
            self.configure_remote(client.clone(), RemoteNetworkConfig::default())?;
            if token.is_cancelled() {
                return Err(pairing_error(RemotePairingError::Cancelled, None));
            }
            let device = psengine_remote::signaling::device_id(&device_id)
                .map_err(|_| AppError::InvalidParams("远程设备 ID 无效".into()))?;
            let connector = RemoteConnector::new(
                tauri::async_runtime::handle().inner().clone(),
                client.clone(),
                RemoteNetworkConfig::default(),
            )
            .map_err(AppError::InvalidParams)?;
            client.clear_failure();
            let artifact = connector
                .pair_only(
                    RemoteTarget {
                        host_id: host_id.clone(),
                        profile: app_core::RemotePlayProtocolProfile::Ps5V1,
                        device: Some(device),
                    },
                    &token,
                    &|stage| {
                        self.publish_pairing(
                            &host_id,
                            match stage {
                                RemotePairingStage::Opening => "opening",
                                RemotePairingStage::Connecting => "connecting",
                                RemotePairingStage::Registering => "registering",
                                RemotePairingStage::Cleaning => "cleaning",
                            },
                            None,
                        );
                    },
                )
                .await
                .map_err(|error| pairing_error(error, client.last_failure()))?;
            let record = app_core::HostRegistrationRecord {
                target: artifact.target,
                credential_ref: None,
                rp_regist_key: artifact.rp_regist_key,
                rp_key: artifact.rp_key,
                rp_key_type: artifact.rp_key_type,
                server_mac: artifact.server_mac,
                server_nickname: artifact.server_nickname,
                completed_at: artifact.completed_at,
                ap_ssid: artifact.ap_ssid,
                ap_bssid: artifact.ap_bssid,
                ap_key: artifact.ap_key,
                ap_name: artifact.ap_name,
            };
            let repository = self.repository.clone();
            let commit_token = token.clone();
            let commit_host = host_id.clone();
            tauri::async_runtime::spawn_blocking(move || {
                app_session::CredentialBackedRegistrationSink::new(
                    repository,
                    Arc::new(super::credentials::SystemRegistrationCredentialStore),
                )
                .persist_registration_record_cancellable(&commit_host, &record, &commit_token)
                .map_err(|error| AppError::Internal(format!("配对凭据保存失败：{error}")))
            })
            .await
            .map_err(|_| AppError::Internal("配对保存任务失败".into()))??;
            let _ = self.app_handle.emit(
                crate::shell::events::HOSTS_UPDATED,
                self.repository.list_hosts(),
            );
            Ok(())
        }
        .await;
        if let Err(error) = &result {
            crate::shell::runtime_logs::record(
                "remote_pairing.failed",
                "session",
                crate::shell::runtime_logs::failure_summary(error),
            );
        }
        self.publish_pairing(
            &host_id,
            if result.is_ok() {
                "completed"
            } else if token.is_cancelled() {
                "cancelled"
            } else {
                "failed"
            },
            result.as_ref().err().map(ToString::to_string),
        );
        result
    }
}
struct PairingGuard<'a>(&'a SessionService);
impl Drop for PairingGuard<'_> {
    fn drop(&mut self) {
        *self
            .0
            .remote_pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.0.remote_pairing_changed.notify_all();
    }
}
fn pairing_error(
    error: RemotePairingError,
    failure: Option<psengine_remote::signaling::PsnRequestFailure>,
) -> AppError {
    // 仅服务错误使用同一次操作且状态一致的诊断；授权/取消等故障保持自身语义。
    let psn_failure = failure.filter(
        |failure| matches!(error, RemotePairingError::Service(status) if status == failure.status),
    );
    let (kind, message) = match error {
        RemotePairingError::Authorization => ("authorization", "PSN 授权已失效，请重新登录".into()),
        RemotePairingError::Service(status) => {
            let operation = psn_failure.as_ref().map(|failure| failure.operation);
            let label = match operation {
                Some("push_address") => "PSN 推送地址查询",
                Some("push_handshake") => "PSN 推送握手",
                Some("create_session") => "PSN 会话创建",
                Some("session_snapshot") => "PSN 会话查询",
                Some("start_ps5" | "start_ps4") => "PSN 主机启动",
                Some("session_message") => "PSN 会话消息",
                Some("delete_session") => "PSN 会话清理",
                _ => "PSN 请求",
            };
            let mut message = format!("{label}被服务拒绝（HTTP {status}）");
            if let Some(code) = psn_failure
                .as_ref()
                .and_then(|failure| failure.service_code.as_deref())
            {
                message.push_str(&format!("，服务错误码：{code}"));
            }
            message.push_str(if status == 403 && operation == Some("push_handshake") {
                "。请重新登录 PSN 更新远程游玩授权，并检查网络代理。也可使用 8 位配对码。"
            } else if status == 403 {
                "。请检查网络代理与 PSN 登录权限，或使用 8 位配对码。"
            } else {
                "。请稍后重试，并检查 PSN 服务与网络状态。"
            });
            ("service", message)
        }
        RemotePairingError::Timeout => ("timeout", "远程配对超时，请检查主机和网络".into()),
        RemotePairingError::Rejected => ("rejected", "主机拒绝远程配对，请检查远程游玩设置".into()),
        RemotePairingError::Cancelled => ("cancelled", "远程配对已取消".into()),
        RemotePairingError::Cleanup => ("cleanup", "远程资源清理失败，请完成清理后重试".into()),
        _ => ("failed", "远程配对失败，请检查账号与目标主机".into()),
    };
    AppError::RemotePairingFailure {
        kind,
        message,
        psn_failure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psengine_remote::signaling::PsnRequestFailure;

    fn failure() -> PsnRequestFailure {
        PsnRequestFailure {
            operation: "push_handshake",
            status: 403,
            service_code: Some("2182118".into()),
            response_kind: "json",
        }
    }
    #[test]
    fn remote_pairing_service_failure_reaches_rpc_and_safe_logs() {
        let error = pairing_error(RemotePairingError::Service(403), Some(failure()));
        let log = crate::shell::runtime_logs::failure_summary(&error);
        assert_eq!(log["category"], "service");
        assert_eq!(log["psnFailure"]["operation"], "push_handshake");
        assert_eq!(log["psnFailure"]["status"], 403);
        assert_eq!(log["psnFailure"]["serviceCode"], "2182118");
        let envelope = crate::shell::rpc::RpcEnvelope::fail(error);
        let error = envelope.error.unwrap();
        assert_eq!(error.code, "APP_REMOTE_PAIRING_FAILURE");
        assert!(error.message.contains("PSN 推送握手"));
        assert!(error.message.contains("HTTP 403"));
        assert!(error.message.contains("重新登录 PSN"));
        assert!(error.message.contains("8 位配对码"));
        assert_eq!(error.details.unwrap()["psnFailure"]["status"], 403);
    }
    #[test]
    fn remote_pairing_discards_stale_service_diagnostics() {
        for error in [
            RemotePairingError::Authorization,
            RemotePairingError::Cancelled,
            RemotePairingError::Service(503),
        ] {
            let error = pairing_error(error, Some(failure()));
            assert!(error.details().unwrap()["psnFailure"].is_null());
        }
        let error = pairing_error(RemotePairingError::Authorization, Some(failure()));
        assert_eq!(error.details().unwrap()["kind"], "authorization");
        assert!(error.to_string().contains("重新登录"));
    }
}
