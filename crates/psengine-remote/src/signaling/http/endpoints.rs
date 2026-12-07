//! PSN服务来源与回环模拟地址，规格见 docs/protocol/psn-signaling.md。
use super::*;
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub(super) api: Url,
    pub(super) discovery: Url,
    pub(super) profile: Url,
    pub(super) local: bool,
}
impl Default for Endpoints {
    fn default() -> Self {
        Self {api:Url::parse("https://web.np.playstation.com/").unwrap(),discovery:Url::parse("https://mobile-pushcl.np.communication.playstation.net/np/serveraddr?version=2.1&fields=keepAliveStatus&keepAliveStatusType=3").unwrap(),profile:Url::parse("https://asm.np.community.playstation.net/asm/v1/apps/me/baseUrls/userProfile").unwrap(),local:false}
    }
}
impl Endpoints {
    pub fn local(base: &str) -> Result<Self> {
        let api = Url::parse(base).map_err(|_| RemoteError::Config("模拟PSN地址"))?;
        if api.scheme() != "http"
            || !api.host_str().is_some_and(loopback)
            || api.path() != "/"
            || !api.username().is_empty()
            || api.password().is_some()
            || api.query().is_some()
            || api.fragment().is_some()
        {
            return Err(RemoteError::Config("模拟服务需要HTTP回环根地址"));
        }
        Ok(Self {
            discovery: api
                .join("np/serveraddr?version=2.1&fields=keepAliveStatus&keepAliveStatusType=3")
                .unwrap(),
            profile: api.join("asm/v1/apps/me/baseUrls/userProfile").unwrap(),
            api,
            local: true,
        })
    }
    pub(super) fn validate(&self, url: &Url) -> Result<()> {
        let host = url.host_str().ok_or(RemoteError::Invalid("PSN服务主机"))?;
        let secure = matches!(url.scheme(), "https" | "wss")
            && [
                "playstation.net",
                "playstation.com",
                "sonyentertainmentnetwork.com",
            ]
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
        let local = self.local && matches!(url.scheme(), "http" | "ws") && loopback(host);
        if !(secure || local)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(RemoteError::Invalid("PSN服务来源"));
        }
        Ok(())
    }
    pub(super) fn sessions(&self) -> Url {
        self.api
            .join("api/sessionManager/v1/remotePlaySessions")
            .unwrap()
    }
    pub(super) fn session(&self, id: &str, suffix: &str) -> Result<Url> {
        uuid(id)?;
        Ok(self
            .api
            .join(&format!(
                "api/sessionManager/v1/remotePlaySessions/{id}/{suffix}"
            ))
            .unwrap())
    }
    pub(super) fn push_url(&self, fqdn: &str) -> Result<Url> {
        if fqdn.len() > 253
            || fqdn.is_empty()
            || fqdn
                .bytes()
                .any(|b| !b.is_ascii_alphanumeric() && !b".-:[]".contains(&b))
        {
            return Err(RemoteError::Invalid("PSN推送域名"));
        }
        let url = Url::parse(&format!(
            "{}://{fqdn}/np/pushNotification",
            if self.local { "ws" } else { "wss" }
        ))
        .map_err(|_| RemoteError::Invalid("PSN推送URL"))?;
        self.validate(&url)?;
        Ok(url)
    }
}
fn loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}
