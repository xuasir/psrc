//! PSN HTTP服务，规格见 docs/protocol/psn-signaling.md。
use super::{
    bounded,
    credentials::*,
    message::{account, string},
    uuid, SessionMessage,
};
use crate::{RemoteError, Result};
use app_core::{CancellationToken, HostPlatform};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;
use zeroize::Zeroizing;

mod creation;
mod diagnostics;
mod endpoints;
mod file_store;
mod journal;
mod request;
mod websocket;
pub(super) use creation::CreateObservation;
pub use creation::PendingCreation;
pub use diagnostics::PsnRequestFailure;
pub use endpoints::Endpoints;
pub use file_store::FileCreationStore;
pub use journal::{CreationHistory, CreationStore};
pub struct PsnClient {
    pub(super) account_id: u64,
    provider: Arc<dyn PsnCredentialProvider>,
    endpoints: Endpoints,
    client: Client,
    creation_gate: Arc<tokio::sync::Semaphore>,
    session_slots: Arc<tokio::sync::Semaphore>,
    journal: std::sync::Mutex<journal::CreationJournal>,
    failure: std::sync::Mutex<Option<PsnRequestFailure>>,
}
impl PsnClient {
    pub fn account_id(&self) -> u64 {
        self.account_id
    }
    pub fn new(
        account_id: u64,
        provider: Arc<dyn PsnCredentialProvider>,
        endpoints: Endpoints,
    ) -> Result<Self> {
        if account_id == 0 {
            return Err(RemoteError::Identity);
        }
        let builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        let client = if endpoints.local {
            builder.no_proxy()
        } else {
            builder
        }
        .build()
        .map_err(|_| RemoteError::PsnTransport("HTTP客户端"))?;
        Ok(Self {
            account_id,
            provider,
            endpoints,
            client,
            creation_gate: Arc::new(tokio::sync::Semaphore::new(1)),
            session_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            journal: std::sync::Mutex::new(journal::CreationJournal::default()),
            failure: std::sync::Mutex::new(None),
        })
    }
    pub(super) async fn credentials(
        &self,
        refresh: bool,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<PsnCredentials> {
        let credentials = bounded(
            "获取PSN凭据",
            self.provider.credentials(refresh, deadline, token),
            deadline,
            token,
        )
        .await?;
        if credentials.account_id != self.account_id {
            return Err(RemoteError::Identity);
        }
        Ok(credentials)
    }
    pub(super) async fn push_address(
        &self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Url> {
        let json = self
            .request(
                Method::GET,
                self.endpoints.discovery.clone(),
                None,
                None,
                deadline,
                token,
            )
            .await?;
        self.endpoints.push_url(string(&json, "fqdn")?)
    }
    pub(super) async fn create_tracked(
        &self,
        push_context: &str,
        deadline: Instant,
        token: &CancellationToken,
        observation: &CreateObservation,
    ) -> Result<String> {
        uuid(push_context)?;
        self.begin_creation(push_context)?;
        let json=self.request_tracked(Method::POST,self.endpoints.sessions(),Some(json!({"remotePlaySessions":[{"members":[{"accountId":"me","deviceUniqueId":"me","platform":"me","pushContexts":[{"pushContextId":push_context}]}]}]})),None,deadline,token,Some(observation)).await?;
        let session = string(&json["remotePlaySessions"][0], "sessionId")?;
        uuid(session)?;
        *observation.id.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.to_owned());
        self.observe_creation(push_context, session, false)?;
        if account(&json["remotePlaySessions"][0]["members"][0]["accountId"])? != self.account_id {
            return Err(RemoteError::Identity);
        }
        self.observe_creation(push_context, session, true)?;
        Ok(session.into())
    }
    pub async fn snapshot(
        &self,
        id: &str,
        view: bool,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Value> {
        let mut url = self.endpoints.sessions();
        if view {
            url.set_query(Some("view=v1.0"));
        }
        self.request(Method::GET, url, None, Some(id), deadline, token)
            .await
    }
    pub async fn start(
        &self,
        id: &str,
        platform: HostPlatform,
        duid: Option<[u8; 32]>,
        data1: &[u8; 16],
        data2: &[u8; 16],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        uuid(id)?;
        let (url, body) = match platform {
            HostPlatform::Ps5 => {
                let duid = duid.ok_or(RemoteError::Invalid("PS5设备标识"))?;
                #[derive(serde::Serialize)]
                #[serde(rename_all = "camelCase")]
                struct InitialParams<'a> {
                    account_id: u64,
                    room_id: u8,
                    session_id: &'a str,
                    client_type: &'a str,
                    data1: &'a str,
                    data2: &'a str,
                }
                let data1 = Zeroizing::new(STANDARD.encode(data1));
                let data2 = Zeroizing::new(STANDARD.encode(data2));
                let params = Zeroizing::new(
                    serde_json::to_string(&InitialParams {
                        account_id: self.account_id,
                        room_id: 0,
                        session_id: id,
                        client_type: "Windows",
                        data1: &data1,
                        data2: &data2,
                    })
                    .map_err(|_| RemoteError::Invalid("PS5启动参数"))?,
                );
                (
                    self.endpoints
                        .api
                        .join("api/cloudAssistedNavigation/v2/users/me/commands")
                        .unwrap(),
                    json!({"commandDetail":{"commandType":"remotePlay","duid":device_hex(&duid),"messageDestination":"SQS","parameters":{"initialParams":&*params},"platform":"PS5"}}),
                )
            }
            HostPlatform::Ps4 => {
                let response = self
                    .request(
                        Method::GET,
                        self.endpoints.profile.clone(),
                        None,
                        None,
                        deadline,
                        token,
                    )
                    .await?;
                let base = string(&response, "url")?;
                let url = Url::parse(&format!(
                    "{}/v1/users/{}/remoteConsole/wakeUp?platform=PS4",
                    base.trim_end_matches('/'),
                    self.account_id
                ))
                .map_err(|_| RemoteError::Invalid("PS4唤醒基址"))?;
                self.endpoints.validate(&url)?;
                (
                    url,
                    json!({"data":{"clientType":"Windows","data1":STANDARD.encode(data1),"data2":STANDARD.encode(data2),"roomId":0,"protocolVer":"10.0","sessionId":id},"dataTypeSuffix":"remotePlay"}),
                )
            }
            HostPlatform::Unknown => return Err(RemoteError::Invalid("PSN主机平台")),
        };
        self.request(Method::POST, url, Some(body), None, deadline, token)
            .await?;
        Ok(())
    }
    pub async fn send_message(
        &self,
        id: &str,
        platform: HostPlatform,
        duid: &[u8; 32],
        message: &SessionMessage,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let payload = message.payload()?;
        let platform = match platform {
            HostPlatform::Ps4 => "PS4",
            HostPlatform::Ps5 => "PS5",
            _ => return Err(RemoteError::Invalid("PSN主机平台")),
        };
        self.request(Method::POST,self.endpoints.session(id,"sessionMessage")?,Some(json!({"channel":"remote_play:1","payload":&*payload,"to":[{"accountId":self.account_id.to_string(),"deviceUniqueId":device_hex(duid),"platform":platform}]})),None,deadline,token).await?;
        Ok(())
    }
    pub async fn delete(
        &self,
        id: &str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        self.request(
            Method::DELETE,
            self.endpoints.session(id, "members/me")?,
            None,
            None,
            deadline,
            token,
        )
        .await?;
        Ok(())
    }
}
pub(super) fn device_hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
