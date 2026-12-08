//! 在线 STUN 列表的有限下载、缓存和内置回退。
use super::*;
use std::sync::OnceLock;
use tokio::sync::Mutex;
use url::Url;

const MAX_LIST_BYTES: usize = 64 * 1024;
struct Cached {
    url: String,
    expires: Instant,
    servers: Vec<StunServer>,
}
static CACHE: OnceLock<Mutex<Vec<Cached>>> = OnceLock::new();

pub(super) fn validate_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| RemoteError::Config("STUN列表地址"))?;
    let loopback = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if value.len() > 2048
        || url.host_str().is_none()
        || !(url.scheme() == "https" || url.scheme() == "http" && loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(RemoteError::Config("STUN列表来源"));
    }
    Ok(url)
}
pub async fn with_discovery(
    config: &StunConfig,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<StunConfig> {
    config.validate()?;
    check(deadline, token)?;
    let mut effective = config.clone();
    let Some(value) = effective.discovery_url.take() else {
        return Ok(effective);
    };
    let url = validate_url(&value)?;
    let mut cache = bounded(
        async { Ok(CACHE.get_or_init(|| Mutex::new(Vec::new())).lock().await) },
        deadline,
        token,
    )
    .await?;
    let discovered = if let Some(cached) = cache
        .iter()
        .find(|entry| entry.url == value && Instant::now() < entry.expires)
    {
        cached.servers.clone()
    } else {
        let end = deadline.min(Instant::now() + Duration::from_secs(2));
        let result = fetch(url, end, token).await;
        check(deadline, token)?;
        let (servers, lifetime) = match result {
            Ok(servers) => (servers, Duration::from_secs(600)),
            Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
            Err(error) => {
                log::info!("STUN在线列表回退内置节点：{error}");
                (Vec::new(), Duration::from_secs(60))
            }
        };
        cache.retain(|entry| entry.url != value && Instant::now() < entry.expires);
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push(Cached {
            url: value,
            expires: Instant::now() + lifetime,
            servers: servers.clone(),
        });
        servers
    };
    drop(cache);
    effective.servers.clear();
    for server in discovered.into_iter().chain(config.servers.iter().cloned()) {
        if effective.servers.len() >= 32 {
            break;
        }
        if !effective.servers.contains(&server) {
            effective.servers.push(server);
        }
    }
    Ok(effective)
}
async fn fetch(url: Url, deadline: Instant, token: &CancellationToken) -> Result<Vec<StunServer>> {
    let local = url.scheme() == "http";
    let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if local {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|_| RemoteError::Config("STUN列表HTTP客户端"))?;
    bounded(
        async {
            let mut response = client
                .get(url)
                .send()
                .await
                .map_err(|_| RemoteError::PsnTransport("STUN列表请求"))?;
            if !response.status().is_success() {
                return Err(RemoteError::Service(response.status().as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|size| size > MAX_LIST_BYTES as u64)
            {
                return Err(RemoteError::Invalid("STUN列表长度"));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| RemoteError::PsnTransport("STUN列表正文"))?
            {
                if bytes.len() + chunk.len() > MAX_LIST_BYTES {
                    return Err(RemoteError::Invalid("STUN列表长度"));
                }
                bytes.extend_from_slice(&chunk);
            }
            let text =
                std::str::from_utf8(&bytes).map_err(|_| RemoteError::Invalid("STUN列表编码"))?;
            let mut servers = Vec::new();
            for line in text.lines().take(512) {
                if let Some(server) = parse_server(line) {
                    if !servers.contains(&server) {
                        servers.push(server);
                    }
                    if servers.len() == 10 {
                        break;
                    }
                }
            }
            if servers.is_empty() {
                return Err(RemoteError::Invalid("STUN列表节点"));
            }
            Ok(servers)
        },
        deadline,
        token,
    )
    .await
}
fn parse_server(line: &str) -> Option<StunServer> {
    let line = line.trim();
    let (host, port) = line.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    let port = port.parse().ok().filter(|port| *port != 0)?;
    let ip = host.parse::<std::net::IpAddr>().ok();
    if host.is_empty()
        || host.len() > 253
        || ip.is_none()
            && !host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        || ip.is_some_and(|ip| !super::super::usable(SocketAddr::new(ip, port)))
    {
        return None;
    }
    Some(StunServer { host, port })
}
