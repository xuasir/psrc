//! PSN 授权与设备查询共享服务；浏览器和凭据存储由平台端口承接。
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::Read, time::Duration};
use url::Url;

const CLIENT_ID: &str = "ba495a24-818c-472b-b12d-ff231c1b5745";
const CLIENT_SECRET: &str = "mvaiZkRsAsI1IBkY";
const TOKEN_URL: &str = "https://auth.api.sonyentertainmentnetwork.com/2.0/oauth/token";
pub const REDIRECT: &str = "https://remoteplay.dl.playstation.net/remoteplay/redirect";
const SCOPE: &str = "psn:clientapp referenceDataService:countryConfig.read pushNotification:webSocket.desktop.connect sessionManager:remotePlaySession.system.update";
const CLIENT_DUID_PREFIX: &str = "0000000700410080";

#[derive(Debug, thiserror::Error)]
pub enum PsnError {
    #[error("invalid_callback")]
    InvalidCallback,
    #[error("authorization_rejected")]
    AuthorizationRejected,
    #[error("network")]
    Network,
    #[error("random_source")]
    RandomSource,
    #[error("http_{0}")]
    Http(u16),
    #[error("invalid_response")]
    InvalidResponse,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub account_id: String,
    pub online_id: String,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub duid: String,
    pub name: String,
    pub remote_play_enabled: bool,
}

pub fn authorization_url(state: &str) -> Result<String, PsnError> {
    if state.len() < 16
        || state.len() > 128
        || !state
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(PsnError::InvalidCallback);
    }
    // 每次授权生成独立客户端 DUID，前缀和 16 字节随机体沿远程游玩客户端格式。
    let mut random = [0; 16];
    getrandom::getrandom(&mut random).map_err(|_| PsnError::RandomSource)?;
    let duid = format!(
        "{CLIENT_DUID_PREFIX}{}",
        random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let mut url =
        Url::parse("https://auth.api.sonyentertainmentnetwork.com/2.0/oauth/authorize").unwrap();
    // 不写死 request_locale / layout_type，让 Sony 登录页按系统浏览器语言与移动端视口自适应。
    url.query_pairs_mut().extend_pairs([
        ("service_entity", "urn:service-entity:psn"),
        ("response_type", "code"),
        ("client_id", CLIENT_ID),
        ("redirect_uri", REDIRECT),
        ("scope", SCOPE),
        ("duid", duid.as_str()),
        ("ui", "pr"),
        ("service_logo", "ps"),
        ("smcid", "remoteplay"),
        ("PlatformPrivacyWs1", "minimal"),
        ("state", state),
    ]);
    Ok(url.into())
}

pub fn callback_code(callback: &str, expected_state: &str) -> Result<String, PsnError> {
    let url = Url::parse(callback).map_err(|_| PsnError::InvalidCallback)?;
    if url.scheme() != "https"
        || url.host_str() != Some("remoteplay.dl.playstation.net")
        || url.path() != "/remoteplay/redirect"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || expected_state.len() < 16
    {
        return Err(PsnError::InvalidCallback);
    }
    let values: Vec<_> = url.query_pairs().collect();
    let codes: Vec<_> = values.iter().filter(|(k, _)| k == "code").collect();
    let states: Vec<_> = values.iter().filter(|(k, _)| k == "state").collect();
    if states.len() != 1 || states[0].1 != expected_state {
        return Err(PsnError::InvalidCallback);
    }
    if values.iter().any(|(k, _)| k == "error") {
        return Err(PsnError::AuthorizationRejected);
    }
    if codes.len() != 1 || codes[0].1.is_empty() || codes[0].1.len() > 4096 {
        return Err(PsnError::InvalidCallback);
    }
    Ok(codes[0].1.to_string())
}

pub fn account_id(user_id: &str) -> Result<String, PsnError> {
    if user_id.is_empty() || !user_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PsnError::InvalidResponse);
    }
    let id: u64 = user_id.parse().map_err(|_| PsnError::InvalidResponse)?;
    if id == 0 {
        return Err(PsnError::InvalidResponse);
    }
    Ok(STANDARD.encode(id.to_le_bytes()))
}

pub struct PsnService {
    client: Client,
}
impl PsnService {
    pub fn new() -> Result<Self, PsnError> {
        Ok(Self {
            client: Client::builder()
                .timeout(Duration::from_secs(20))
                .connect_timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| PsnError::Network)?,
        })
    }
    pub fn exchange(&self, callback: &str, state: &str) -> Result<Tokens, PsnError> {
        let code = callback_code(callback, state)?;
        self.token(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("scope", SCOPE),
            ("redirect_uri", REDIRECT),
        ])
    }
    pub fn refresh(&self, refresh_token: &str) -> Result<Tokens, PsnError> {
        self.token(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", SCOPE),
            ("redirect_uri", REDIRECT),
        ])
    }
    fn token(&self, form: &[(&str, &str)]) -> Result<Tokens, PsnError> {
        let response = self
            .client
            .post(TOKEN_URL)
            .basic_auth(CLIENT_ID, Some(CLIENT_SECRET))
            .form(form)
            .send()
            .map_err(|_| PsnError::Network)?;
        let json = response_json_with_oauth(response, true)?;
        let access_token = string(&json, "access_token")?;
        let refresh_token = string(&json, "refresh_token")?;
        let expires_in = json["expires_in"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= 365 * 86400)
            .ok_or(PsnError::InvalidResponse)?;
        Ok(Tokens {
            access_token,
            refresh_token,
            expires_in,
        })
    }
    pub fn identity(&self, access_token: &str) -> Result<Identity, PsnError> {
        // 服务固定接口将 token 放在路径；所有错误仅携带分类，避免 URL 泄露。
        let mut url = Url::parse(TOKEN_URL).unwrap();
        url.path_segments_mut().unwrap().push(access_token);
        let response = self
            .client
            .get(url)
            .basic_auth(CLIENT_ID, Some(CLIENT_SECRET))
            .send()
            .map_err(|_| PsnError::Network)?;
        let json = response_json(response)?;
        let account_id = account_id(&string(&json, "user_id")?)?;
        let online_id = json["online_id"].as_str().unwrap_or("").to_owned();
        Ok(Identity {
            account_id,
            online_id,
        })
    }
    pub fn devices(&self, access_token: &str) -> Result<Vec<Device>, PsnError> {
        let mut devices = Vec::new();
        // 当前服务能力是 PS5；分页有界并去重，PS4 使用 LAN / 手工添加。
        for offset in (0..100).step_by(10) {
            let response = self.client.get("https://web.np.playstation.com/api/cloudAssistedNavigation/v2/users/me/clients")
                .query(&[("platform", "PS5"), ("includeFields", "device"), ("limit", "10"), ("offset", &offset.to_string())])
                .header("Accept-Language", "jp")
                .bearer_auth(access_token).send().map_err(|_| PsnError::Network)?;
            let json = response_json(response)?;
            let page = parse_devices(&json)?;
            let count = json["clients"].as_array().unwrap().len();
            for device in page {
                if !devices.iter().any(|d: &Device| d.duid == device.duid) {
                    devices.push(device);
                }
            }
            if count < 10 {
                return Ok(devices);
            }
        }
        Err(PsnError::InvalidResponse)
    }
}
fn response_json(response: Response) -> Result<Value, PsnError> {
    response_json_with_oauth(response, false)
}
fn response_json_with_oauth(response: Response, oauth: bool) -> Result<Value, PsnError> {
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    response
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| PsnError::Network)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(PsnError::InvalidResponse);
    }
    parse_response_json(status, &bytes, oauth)
}
fn parse_response_json(status: u16, bytes: &[u8], oauth: bool) -> Result<Value, PsnError> {
    let json = serde_json::from_slice::<Value>(bytes);
    // OAuth 的 invalid_grant 表示授权码或刷新令牌失效；403 保留为服务拒绝。
    if status == 401
        || (oauth && status == 400 && json.as_ref().is_ok_and(|v| v["error"] == "invalid_grant"))
    {
        return Err(PsnError::AuthorizationRejected);
    }
    if !(200..300).contains(&status) {
        return Err(PsnError::Http(status));
    }
    json.map_err(|_| PsnError::InvalidResponse)
}
fn string(json: &Value, key: &str) -> Result<String, PsnError> {
    json[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or(PsnError::InvalidResponse)
}
pub fn parse_devices(json: &Value) -> Result<Vec<Device>, PsnError> {
    json["clients"]
        .as_array()
        .ok_or(PsnError::InvalidResponse)?
        .iter()
        .map(|client| {
            let duid = string(client, "duid")?;
            if duid.len() != 64 || !duid.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(PsnError::InvalidResponse);
            }
            let device = &client["device"];
            let features = device["enabledFeatures"]
                .as_array()
                .ok_or(PsnError::InvalidResponse)?;
            Ok(Device {
                duid: duid.to_ascii_lowercase(),
                name: string(device, "name")?,
                remote_play_enabled: features.iter().any(|f| f.as_str() == Some("remotePlay")),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_and_identity_boundaries() {
        let state = "0123456789abcdef0123456789abcdef";
        let valid = format!("{REDIRECT}?code=a%2Bb&state={state}");
        assert_eq!(callback_code(&valid, state).unwrap(), "a+b");
        for bad in [
            valid.replace("remoteplay.dl.playstation.net", "evil.example"),
            format!("{valid}&code=c"),
            format!("{valid}&state={state}"),
            valid.replace(state, "wrong"),
            format!("{valid}#fragment"),
        ] {
            assert!(callback_code(&bad, state).is_err());
        }
        assert_eq!(account_id("1").unwrap(), "AQAAAAAAAAA=");
        assert_eq!(account_id("18446744073709551615").unwrap(), "//////////8=");
        for bad in ["-1", "1.0", "0", "18446744073709551616"] {
            assert!(account_id(bad).is_err());
        }
    }
    #[test]
    fn authorization_reuses_session_and_preserves_remote_scopes() {
        let state = "0123456789abcdef0123456789abcdef";
        let url = Url::parse(&authorization_url(state).unwrap()).unwrap();
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert!(!query.contains_key("prompt"));
        assert!(!query.contains_key("request_locale"));
        assert!(!query.contains_key("layout_type"));
        assert_eq!(query["scope"], SCOPE);
        assert_eq!(query["state"], state);
        assert_eq!(query["redirect_uri"], REDIRECT);
        let duid = &query["duid"];
        assert_eq!(duid.len(), 48);
        assert!(duid.starts_with(CLIENT_DUID_PREFIX));
        assert!(duid
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        assert_eq!(
            url.query_pairs().filter(|(key, _)| key == "duid").count(),
            1
        );
        let next = Url::parse(&authorization_url(state).unwrap()).unwrap();
        let next_duid = next.query_pairs().find(|(key, _)| key == "duid").unwrap().1;
        assert_ne!(duid, &next_duid);
    }
    #[test]
    fn response_distinguishes_expired_grants_and_service_rejection() {
        assert!(matches!(
            parse_response_json(401, b"", false),
            Err(PsnError::AuthorizationRejected)
        ));
        assert!(matches!(
            parse_response_json(403, b"", false),
            Err(PsnError::Http(403))
        ));
        let expired = br#"{"error":"invalid_grant"}"#;
        assert!(matches!(
            parse_response_json(400, expired, true),
            Err(PsnError::AuthorizationRejected)
        ));
        assert!(matches!(
            parse_response_json(400, expired, false),
            Err(PsnError::Http(400))
        ));
        assert!(matches!(
            parse_response_json(400, br#"{"error":"invalid_client"}"#, true),
            Err(PsnError::Http(400))
        ));
    }
    #[test]
    fn devices_preserve_capability() {
        let json = serde_json::json!({"clients":[{"duid":"ab".repeat(32),"device":{"name":"Home PS5","enabledFeatures":["remotePlay"]}}]});
        assert!(parse_devices(&json).unwrap()[0].remote_play_enabled);
        assert!(parse_devices(&serde_json::json!({})).is_err());
    }
}
