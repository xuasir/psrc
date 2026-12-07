//! 显式维护入口：使用原系统凭据恢复被旧实例覆盖的主机公开资料。
use crate::error::{AppError, AppResult};
use app_hosts::HostRepository;
use app_session::RegistrationCredentialStore;
use tauri::Manager;

pub(crate) fn restore_if_requested(
    app: &tauri::AppHandle,
    repository: &dyn HostRepository,
) -> AppResult<()> {
    let mut args = std::env::args().skip(1);
    let Some(reference) = args
        .find(|arg| arg == "--restore-registration")
        .map(|_| args.next())
    else {
        return Ok(());
    };
    let reference =
        reference.ok_or_else(|| AppError::InvalidParams("请提供原配对凭据引用".into()))?;
    let path = app.path().app_data_dir()?.join("hosts.json");
    let name = restore(
        repository,
        &crate::mods::session::credentials::SystemRegistrationCredentialStore,
        &reference,
        || {
            let backup = path.with_file_name("hosts.before-registration-recovery.json");
            if !backup.exists() {
                std::fs::copy(&path, &backup)
                    .map_err(|_| AppError::Internal("备份原主机资料失败".into()))?;
            }
            Ok(())
        },
    )?;
    super::runtime_logs::record(
        "hosts.registration_restored",
        "hosts",
        serde_json::json!({}),
    );
    log::info!("已恢复主机 {name} 的配对资料");
    Ok(())
}

fn restore(
    repository: &dyn HostRepository,
    credentials: &dyn RegistrationCredentialStore,
    reference: &str,
    before_commit: impl FnOnce() -> AppResult<()>,
) -> AppResult<String> {
    let record = credentials
        .read(reference)
        .map_err(|_| AppError::Internal("读取原配对凭据失败，请允许应用访问钥匙串".into()))?;
    let target = record
        .target
        .as_ref()
        .ok_or_else(|| AppError::InvalidParams("恢复凭据需要包含主机型号".into()))?;
    if record.server_mac.len() != 12 || !record.server_mac.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidParams("恢复凭据的主机 MAC 无效".into()));
    }
    let hosts = repository
        .list_hosts()
        .into_iter()
        .map(|host| repository.get_host_by_id(&host.id))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AppError::Internal("读取当前主机库失败".into()))?;
    let mut matches = hosts.into_iter().filter(|host| {
        host.id.eq_ignore_ascii_case(&record.server_mac)
            || host
                .discovery
                .as_ref()
                .and_then(|d| d.protocol_data.host_id.as_deref())
                .is_some_and(|id| id.eq_ignore_ascii_case(&record.server_mac))
    });
    let host = matches
        .next()
        .filter(|_| matches.next().is_none())
        .ok_or_else(|| AppError::InvalidParams("恢复凭据需要唯一匹配当前主机".into()))?;
    if host.platform != target.profile.platform() || host.registration_record.is_some() {
        return Err(AppError::InvalidParams(
            "恢复目标需型号匹配并处于待配对状态".into(),
        ));
    }
    let mut metadata = record.public_metadata();
    metadata.credential_ref = Some(reference.into());
    before_commit()?;
    repository
        .persist_registration_record(&host.id, &metadata)
        .map_err(|_| AppError::Internal("恢复主机资料提交失败".into()))?;
    Ok(host.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::{
        HostKind, HostPlatform, HostRegistrationRecord, HostRegistrationTarget, ManualHostDraft,
        RemotePlayProtocolProfile,
    };
    use app_hosts::InMemoryHostRepository;

    struct Vault;
    impl RegistrationCredentialStore for Vault {
        fn read(&self, _: &str) -> Result<HostRegistrationRecord, app_session::SessionError> {
            Ok(HostRegistrationRecord {
                target: Some(HostRegistrationTarget {
                    profile: RemotePlayProtocolProfile::Ps5V1,
                    registration_port: 9295,
                    session_port: 997,
                    psn_account_id: None,
                }),
                credential_ref: None,
                rp_regist_key: "private-regist".into(),
                rp_key: "private-key".into(),
                rp_key_type: 1,
                server_mac: "aabbccddeeff".into(),
                server_nickname: None,
                completed_at: "2026-12-06T02:25:43Z".into(),
                ap_ssid: None,
                ap_bssid: None,
                ap_key: Some("private-ap".into()),
                ap_name: None,
            })
        }
        fn write(
            &self,
            _: &str,
            _: &HostRegistrationRecord,
        ) -> Result<(), app_session::SessionError> {
            unreachable!()
        }
        fn remove(&self, _: &str) -> Result<(), app_session::SessionError> {
            unreachable!()
        }
    }
    fn repository() -> InMemoryHostRepository {
        let repository = InMemoryHostRepository::empty();
        repository
            .upsert_manual_host(ManualHostDraft {
                id: None,
                name: "PS5".into(),
                address: "192.0.2.10".into(),
                platform: HostPlatform::Ps5,
                labels: vec![],
                note: None,
            })
            .unwrap();
        repository
    }
    fn set_identity(repository: &InMemoryHostRepository, mac: &str) {
        repository
            .upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
                id: mac.into(),
                name: "PS5".into(),
                address: "192.0.2.10".into(),
                platform: HostPlatform::Ps5,
                state: app_core::HostConnectionState::Ready,
                capabilities: vec![],
                labels: vec![],
                note: None,
                seen_at: "2026-12-06T03:00:00Z".into(),
                protocol_data: app_core::HostDiscoveryProtocolData {
                    host_id: Some(mac.into()),
                    ..Default::default()
                },
            }])
            .unwrap();
    }
    #[test]
    fn recovery_restores_public_metadata_and_preserves_newer_pairing() {
        let repository = repository();
        set_identity(&repository, "AABBCCDDEEFF");
        restore(&repository, &Vault, "original-reference", || Ok(())).unwrap();
        let host = repository.get_host_by_id("manual-1").unwrap();
        assert_eq!(host.kind, HostKind::Registered);
        let record = host.registration_record.unwrap();
        assert_eq!(record.credential_ref.as_deref(), Some("original-reference"));
        assert_eq!(record.rp_key_type, 1);
        assert!(!serde_json::to_string(&record).unwrap().contains("private"));
        assert_eq!(repository.preferences()["manual-1"].saved, Some(true));
        assert!(restore(&repository, &Vault, "other-reference", || panic!(
            "preserve new pairing"
        ))
        .is_err());
    }
    #[test]
    fn recovery_rejects_credentials_for_another_physical_console() {
        let repository = repository();
        set_identity(&repository, "112233445566");
        assert!(
            restore(&repository, &Vault, "original-reference", || panic!(
                "identity checked before backup"
            ))
            .is_err()
        );
        assert!(repository
            .get_host_by_id("manual-1")
            .unwrap()
            .registration_record
            .is_none());
    }
}
