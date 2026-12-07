use super::service::SessionService;

impl SessionService {
    pub(super) fn poll_protocol_events_once(&self) -> crate::error::AppResult<usize> {
        let mut handled = 0;
        for _ in 0..16 {
            let (before, result, event_changed) = self.with_domain(|domain| {
                let before = domain.snapshot();
                let revision = domain.control_event_revision();
                domain.poll_control_signal()?;
                let result = domain.poll_media_signal()?;
                Ok((before, result, revision != domain.control_event_revision()))
            })?;
            if result.snapshot == before && !event_changed {
                break;
            }
            if result.snapshot != before {
                if result.snapshot.registration != before.registration {
                    self.emit_registration(app_core::RegistrationEvent {
                        registration: result.snapshot.registration.clone(),
                        session_phase: result.snapshot.phase.clone(),
                    });
                    if result.snapshot.registration.phase == app_core::RegistrationPhase::Completed
                    {
                        self.emit_hosts_updated();
                    }
                }
                self.emit_snapshot(result.snapshot);
            }
            handled += 1;
        }
        Ok(handled)
    }

    pub fn shutdown_control(&self) {
        self.cancel_remote_pairing();
        let active = self
            .remote_pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (active, timeout) = self
            .remote_pairing_changed
            .wait_timeout_while(active, std::time::Duration::from_secs(15), |value| {
                value.is_some()
            })
            .unwrap_or_else(|e| e.into_inner());
        if timeout.timed_out() && active.is_some() {
            log::warn!("远程配对退出清理超时");
        }
        drop(active);
        let cleanup = self.with_domain(|domain| {
            domain.disconnect();
            Ok(domain.take_remote_cleanup())
        });
        if let Ok(cleanup) = cleanup {
            // 部分准备、候选、成员和已移交映射的有限清理链共用退出预算。
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            for item in cleanup {
                if let Err(reason) =
                    item.wait(deadline.saturating_duration_since(std::time::Instant::now()))
                {
                    log::warn!("远程退出清理：{reason}");
                }
            }
        }
    }

    /// PSN登录宿主注入凭据端口，协议层复用Tauri运行时。
    pub fn configure_remote(
        &self,
        client: std::sync::Arc<psengine_remote::signaling::PsnClient>,
        config: app_session::remote::RemoteNetworkConfig,
    ) -> crate::error::AppResult<()> {
        if !client.has_creation_store() {
            use tauri::Manager;
            let directory = self
                .app_handle
                .path()
                .app_data_dir()
                .map_err(|error| crate::error::AppError::Internal(error.to_string()))?;
            let store =
                super::creation_store::FileCreationStore::open(directory, client.account_id())
                    .map_err(|error| crate::error::AppError::Internal(error.to_string()))?;
            client
                .attach_creation_store(std::sync::Arc::new(store))
                .map_err(|error| crate::error::AppError::Internal(error.to_string()))?;
        }
        let connector = app_session::remote::RemoteConnector::new(
            tauri::async_runtime::handle().inner().clone(),
            client,
            config,
        )
        .map_err(crate::error::AppError::InvalidParams)?;
        self.with_domain(|domain| domain.configure_remote(connector))
    }

    pub fn connect_remote(
        &self,
        host_id: String,
        device_id: Option<String>,
    ) -> crate::error::AppResult<app_core::SessionActionResult> {
        let device = device_id
            .as_deref()
            .map(psengine_remote::signaling::device_id)
            .transpose()
            .map_err(|e| crate::error::AppError::InvalidParams(e.to_string()))?;
        let result = self.with_domain(|domain| domain.connect_remote(host_id, device))?;
        self.emit_snapshot(result.snapshot.clone());
        Ok(result)
    }
}
