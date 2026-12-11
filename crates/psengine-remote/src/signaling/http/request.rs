//! 有截止时间、身份一致性和单次401刷新，规格见 docs/protocol/psn-signaling.md。
use super::diagnostics::request_operation;
use super::*;
impl PsnClient {
    pub(super) async fn request(
        &self,
        method: Method,
        url: Url,
        body: Option<Value>,
        session: Option<&str>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Value> {
        self.request_tracked(method, url, body, session, deadline, token, None)
            .await
    }
    pub(super) async fn request_tracked(
        &self,
        method: Method,
        url: Url,
        body: Option<Value>,
        session: Option<&str>,
        deadline: Instant,
        token: &CancellationToken,
        observation: Option<&CreateObservation>,
    ) -> Result<Value> {
        self.endpoints.validate(&url)?;
        let operation = request_operation(&method, &url);
        let body = body.map(|v| Zeroizing::new(v.to_string()));
        for refresh in [false, true] {
            let credentials = self.credentials(refresh, deadline, token).await?;
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .bearer_auth(credentials.bearer());
            // example 按接口设置头字段；启动与 PS4 profile 使用官方客户端标识。
            if matches!(operation, "start_ps5" | "start_ps4" | "ps4_profile") {
                request = request.header("User-Agent", "RpNetHttpUtilImpl");
            }
            if method != Method::GET || operation == "ps4_profile" {
                request = request.header("Content-Type", "application/json; charset=utf-8");
            }
            if matches!(operation, "start_ps4" | "ps4_profile") {
                request = request.header("Connection", "Keep-Alive");
            }
            if let Some(session) = session {
                uuid(session)?;
                if operation == "session_snapshot" {
                    request = request.header("X-PSN-SESSION-MANAGER-SESSION-IDS", session);
                }
            }
            if let Some(body) = &body {
                request = request.body(body.to_string());
            }
            let mut response = bounded(
                operation,
                async {
                    if let Some(observation) = observation {
                        self.submit_creation(&observation.context)?;
                        observation
                            .submitted
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    request.send().await.map_err(|error| {
                        // 连接尚未建立，本次 POST 没有到达 HTTP 服务。无响应或读正文失败仍属已提交。
                        if error.is_connect() {
                            if let Some(observation) = observation {
                                observation
                                    .submitted
                                    .store(false, std::sync::atomic::Ordering::Release);
                            }
                        }
                        http_transport_error(operation, error)
                    })
                },
                deadline,
                token,
            )
            .await
            .inspect_err(|error| log::warn!("PSN请求失败：operation={operation} cause={error}"))?;
            let status = response.status().as_u16();
            if !(200..300).contains(&status) && !(method == Method::DELETE && status == 404) {
                self.record_response_failure(operation, &mut response, deadline, token)
                    .await;
            }
            if status == 401 && !refresh {
                if let Some(observation) = observation {
                    observation
                        .submitted
                        .store(false, std::sync::atomic::Ordering::Release);
                }
                continue;
            }
            if status == 401 {
                return Err(RemoteError::Authorization);
            }
            if method == Method::DELETE && status == 404 {
                return Ok(Value::Null);
            }
            if !(200..300).contains(&status) {
                return Err(RemoteError::Service(status));
            }
            return bounded(
                operation,
                async {
                    let mut bytes = Zeroizing::new(Vec::new());
                    while let Some(chunk) = response
                        .chunk()
                        .await
                        .map_err(|error| http_transport_error(operation, error))?
                    {
                        if bytes.len() + chunk.len() > 1024 * 1024 {
                            return Err(RemoteError::Invalid("PSN HTTP响应超限"));
                        }
                        bytes.extend(chunk);
                    }
                    // 这几个写接口以 HTTP 状态确认，成功正文可以是纯文本。
                    if bytes.is_empty()
                        || matches!(
                            operation,
                            "start_ps5" | "start_ps4" | "session_message" | "delete_session"
                        )
                    {
                        Ok(Value::Null)
                    } else {
                        serde_json::from_slice(&bytes)
                            .map_err(|_| RemoteError::Invalid("PSN HTTP JSON"))
                    }
                },
                deadline,
                token,
            )
            .await;
        }
        Err(RemoteError::Authorization)
    }
}

fn http_transport_error(operation: &'static str, error: reqwest::Error) -> RemoteError {
    if error.is_timeout() {
        RemoteError::Timeout(operation)
    } else {
        RemoteError::PsnTransport(operation)
    }
}
