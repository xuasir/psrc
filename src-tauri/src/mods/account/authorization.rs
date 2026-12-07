use super::*;
use tauri::{WebviewUrl, WebviewWindowBuilder};

impl AccountService {
    pub async fn begin_login(self: &Arc<Self>) -> AppResult<AccountSnapshot> {
        let app = self.inner.app.clone();
        if let Some(window) = app.get_webview_window("psn-login") {
            window.close()?;
        }
        let mut random = [0; 24];
        getrandom::getrandom(&mut random)
            .map_err(|_| AppError::Internal("系统随机源不可用".into()))?;
        let nonce: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let url = app_psn::authorization_url(&nonce)
            .map_err(|e| AppError::InvalidParams(psn_message(&e)))?;
        let generation = {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.generation += 1;
            state.pending = Some(PendingAuthorization {
                nonce,
                deadline: Instant::now() + std::time::Duration::from_secs(300),
                exchanging: false,
            });
            state.snapshot.authorizing = true;
            state.snapshot.error = None;
            state.generation
        };
        self.publish();
        let account = self.clone();
        let close = self.clone();
        let built = WebviewWindowBuilder::new(
            &app,
            "psn-login",
            WebviewUrl::External(
                url.parse()
                    .map_err(|_| AppError::Internal("PSN 授权地址无效".into()))?,
            ),
        )
        .title("登录 PlayStation Network")
        .inner_size(520., 760.)
        .on_navigation(move |url| {
            if url.scheme() == "https"
                && url.host_str() == Some("remoteplay.dl.playstation.net")
                && url.path() == "/remoteplay/redirect"
            {
                let account = account.clone();
                let callback = url.to_string();
                tauri::async_runtime::spawn(async move {
                    account.complete_login(generation, callback).await;
                });
                return false;
            }
            matches!(url.scheme(), "https" | "about")
        })
        .build();
        match built {
            Ok(window) => {
                window.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::Destroyed) {
                        let mut state = close.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                        if state.generation == generation && state.snapshot.authorizing {
                            state.generation += 1;
                            state.pending = None;
                            state.snapshot.authorizing = false;
                            drop(state);
                            close.restore_remote();
                            close.publish();
                        }
                    }
                });
            }
            Err(error) => {
                self.cancel_login();
                return Err(error.into());
            }
        }
        let timeout = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            let expired = timeout
                .inner
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .expire_authorization(generation, Instant::now());
            if expired {
                crate::shell::runtime_logs::record(
                    "account.authorization-timeout",
                    "account",
                    serde_json::json!({}),
                );
                timeout.restore_remote();
                timeout.publish();
                if let Some(window) = timeout.inner.app.get_webview_window("psn-login") {
                    let _ = window.close();
                }
            }
        });
        Ok(self.snapshot())
    }
    async fn complete_login(self: Arc<Self>, generation: u64, callback: String) {
        let nonce = {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            if state.expire_authorization(generation, Instant::now()) {
                drop(state);
                self.restore_remote();
                self.publish();
                return;
            }
            let Some(pending) = state.pending.as_mut() else {
                return;
            };
            if pending.exchanging {
                return;
            }
            pending.exchanging = true;
            pending.nonce.clone()
        };
        let inner = self.inner.clone();
        let exchanged = tauri::async_runtime::spawn_blocking(move || {
            let callback = zeroize::Zeroizing::new(callback);
            let _network = inner.network.lock().unwrap_or_else(|e| e.into_inner());
            let service = PsnService::new().map_err(|e| AppError::Internal(psn_message(&e)))?;
            let tokens = service
                .exchange(&callback, &nonce)
                .map_err(|e| AppError::InvalidParams(psn_message(&e)))?;
            let identity = service
                .identity(&tokens.access_token)
                .map_err(|e| AppError::Internal(psn_message(&e)))?;
            Ok::<_, AppError>(vault::SavedAccount {
                expires_at: unix_time().saturating_add(tokens.expires_in),
                tokens,
                identity,
            })
        })
        .await
        .map_err(|_| AppError::Internal("PSN 授权任务结束异常".into()))
        .and_then(|value| value);
        let result = {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            if state.expire_authorization(generation, Instant::now()) {
                drop(state);
                self.restore_remote();
                self.publish();
                return;
            }
            state.pending = None;
            state.snapshot.authorizing = false;
            match exchanged.and_then(|saved| {
                vault::save(&saved)?;
                Ok(saved)
            }) {
                Ok(saved) => {
                    state.saved = Some(saved);
                    state.snapshot.error = None;
                    state.snapshot.devices.clear();
                    state.update_identity();
                    Ok(())
                }
                Err(error) => {
                    state.snapshot.error = Some(error.to_string());
                    Err(error)
                }
            }
        };
        self.publish();
        if result.is_ok() {
            let state = self.inner.app.state::<crate::AppState>();
            match self
                .client()
                .and_then(|client| state.session.configure_psn(client))
            {
                Ok(()) => {
                    let _ = self.devices().await;
                }
                Err(error) => {
                    self.inner
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .snapshot
                        .error = Some(error.to_string());
                    self.publish();
                }
            }
            if let Some(window) = self.inner.app.get_webview_window("psn-login") {
                let _ = window.close();
            }
        } else {
            self.restore_remote();
        }
    }
}
