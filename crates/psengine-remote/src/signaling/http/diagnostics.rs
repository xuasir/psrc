//! 失败接口和服务错误码的有界诊断；原始正文与授权信息只用于解析。
use super::*;
use serde::Serialize;

pub(super) const ERROR_BODY_LIMIT: usize = 8192;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PsnRequestFailure {
    pub operation: &'static str,
    pub status: u16,
    pub service_code: Option<String>,
    pub response_kind: &'static str,
}
impl PsnRequestFailure {
    pub(in crate::signaling) fn from_response(
        operation: &'static str,
        status: u16,
        content_type: Option<&str>,
        body: &[u8],
    ) -> Self {
        let content_type = content_type.unwrap_or("");
        let response_kind = if content_type.contains("json") {
            "json"
        } else if content_type.contains("html") {
            "html"
        } else {
            "other"
        };
        let service_code = if body.len() <= ERROR_BODY_LIMIT {
            serde_json::from_slice::<Value>(body).ok().and_then(|json| {
                ["/error/code", "/errorCode", "/code", "/error"]
                    .into_iter()
                    .find_map(|path| {
                        let value = json.pointer(path)?;
                        let code = match value {
                            Value::String(code) => code.clone(),
                            Value::Number(code) => code.to_string(),
                            _ => return None,
                        };
                        (!code.is_empty()
                            && code.len() <= 64
                            && code
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
                        .then_some(code)
                    })
            })
        } else {
            None
        };
        Self {
            operation,
            status,
            service_code,
            response_kind,
        }
    }
}
impl PsnClient {
    pub(super) async fn record_response_failure(
        &self,
        operation: &'static str,
        response: &mut reqwest::Response,
        deadline: Instant,
        token: &CancellationToken,
    ) {
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("Content-Type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = bounded(
            operation,
            async {
                let mut bytes = zeroize::Zeroizing::new(Vec::new());
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| RemoteError::PsnTransport("HTTP错误响应"))?
                {
                    if bytes.len() + chunk.len() > ERROR_BODY_LIMIT {
                        return Ok(None);
                    }
                    bytes.extend(chunk);
                }
                Ok(Some(bytes))
            },
            deadline.min(Instant::now() + Duration::from_millis(200)),
            token,
        )
        .await
        .ok()
        .flatten();
        self.record_failure(PsnRequestFailure::from_response(
            operation,
            status,
            content_type.as_deref(),
            bytes.as_deref().map_or(&[], |bytes| bytes.as_slice()),
        ));
    }
    /// 只保留最近一条有限诊断，宿主按最终错误状态选择是否呈现。
    pub fn last_failure(&self) -> Option<PsnRequestFailure> {
        self.failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    /// 宿主在新操作开始前清空诊断，保证同状态码重试使用本次请求证据。
    pub fn clear_failure(&self) {
        self.failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
    pub(in crate::signaling) fn record_failure(&self, failure: PsnRequestFailure) {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(failure);
    }
}
pub(super) fn request_operation(method: &Method, url: &Url) -> &'static str {
    let path = url.path();
    if path == "/np/serveraddr" {
        "push_address"
    } else if path.ends_with("/remotePlaySessions") {
        if method == Method::GET {
            "session_snapshot"
        } else {
            "create_session"
        }
    } else if path.ends_with("/commands") {
        "start_ps5"
    } else if path.ends_with("/baseUrls/userProfile") {
        "ps4_profile"
    } else if path.contains("/remoteConsole/wakeUp") {
        "start_ps4"
    } else if path.ends_with("/sessionMessage") {
        "session_message"
    } else if path.ends_with("/members/me") {
        "delete_session"
    } else {
        "psn_request"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_diagnostics_keep_only_bounded_codes_and_response_kind() {
        let failure = PsnRequestFailure::from_response(
            "create_session",
            403,
            Some("application/json"),
            br#"{"error":{"code":2182118,"message":"secret token"},"accessToken":"secret"}"#,
        );
        assert_eq!(failure.service_code.as_deref(), Some("2182118"));
        assert_eq!(failure.response_kind, "json");
        assert!(!serde_json::to_string(&failure).unwrap().contains("secret"));
        for body in [
            br#"{"error":{"code":"Bearer secret"}}"#.as_slice(),
            br#"{"error":{"code":"https://example.invalid/token"}}"#.as_slice(),
            &vec![b'A'; ERROR_BODY_LIMIT + 1],
        ] {
            assert!(
                PsnRequestFailure::from_response("push_address", 403, None, body)
                    .service_code
                    .is_none()
            );
        }
        let html = PsnRequestFailure::from_response(
            "push_handshake",
            403,
            Some("text/html"),
            b"<html>denied</html>",
        );
        assert_eq!(html.response_kind, "html");
        assert!(html.service_code.is_none());
    }
}
