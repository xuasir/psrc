//! 可选UPnP IGD发现与映射，规格见 docs/protocol/holepunch.md。
mod xml;
use super::{bounded, check, local_ip, usable, MappingFuture, PortMappingProvider};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use reqwest::{Client, Method};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
use url::Url;
pub struct UpnpGateway {
    client: Client,
    control: Url,
    service: String,
    interface: Ipv4Addr,
}
impl UpnpGateway {
    pub async fn discover(
        interface: Ipv4Addr,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        let end = deadline.min(Instant::now() + Duration::from_secs(3));
        let socket = UdpSocket::bind((interface, 0)).await?;
        let packet=b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\n\r\n";
        bounded(
            async {
                socket.send_to(packet, "239.255.255.250:1900").await?;
                Ok(())
            },
            end,
            token,
        )
        .await?;
        let mut bytes = [0; 4097];
        let mut visited = Vec::new();
        for _ in 0..16 {
            let (size, source) = bounded(
                async { Ok(socket.recv_from(&mut bytes).await?) },
                end,
                token,
            )
            .await?;
            let Ok(location) = ssdp_location(&bytes[..size], source) else {
                continue;
            };
            if visited.contains(&location) {
                continue;
            }
            visited.push(location.clone());
            let interface = if interface.is_unspecified() {
                // 默认 SSDP 出口由系统选择，描述/SOAP 使用回应来源对应的实际接口。
                let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
                route.connect(source).await?;
                match route.local_addr()?.ip() {
                    IpAddr::V4(address) => address,
                    IpAddr::V6(_) => continue,
                }
            } else {
                interface
            };
            match Self::from_location(interface, location, source.ip(), end, token).await {
                Ok(gateway) => return Ok(gateway),
                Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
                Err(_) => check(end, token)?,
            }
        }
        Err(RemoteError::Timeout("UPnP发现"))
    }
    /// 已验证的SSDP来源可由宿主或本地模拟服务提供。
    pub async fn from_location(
        interface: Ipv4Addr,
        location: Url,
        source: IpAddr,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        validate_location(&location, source)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .local_address(IpAddr::V4(interface))
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| RemoteError::Config("UPnP HTTP客户端"))?;
        let (status, body) = http(client.get(location.clone()), deadline, token).await?;
        if !status.is_success() {
            return Err(RemoteError::Service(status.as_u16()));
        }
        let nodes = xml::parse(&body)?;
        for (index, node) in nodes.iter().enumerate() {
            if node.name != "service" {
                continue;
            }
            let Ok(service) = xml::child(&nodes, index, "serviceType") else {
                continue;
            };
            if !matches!(
                service,
                "urn:schemas-upnp-org:service:WANIPConnection:1"
                    | "urn:schemas-upnp-org:service:WANIPConnection:2"
                    | "urn:schemas-upnp-org:service:WANPPPConnection:1"
            ) {
                continue;
            }
            let control = location
                .join(xml::child(&nodes, index, "controlURL")?)
                .map_err(|_| RemoteError::Invalid("UPnP控制URL"))?;
            validate_location(&control, source)?;
            if control.origin() != location.origin() {
                return Err(RemoteError::Invalid("UPnP控制来源"));
            }
            return Ok(Self {
                client,
                control,
                service: service.into(),
                interface,
            });
        }
        Err(RemoteError::Invalid("UPnP缺少WAN服务"))
    }
    async fn soap(
        &self,
        action: &str,
        parameters: &str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<xml::SoapResponse> {
        let body=format!("<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{}\">{parameters}</u:{action}></s:Body></s:Envelope>",self.service);
        let request = self
            .client
            .request(Method::POST, self.control.clone())
            .header("CONTENT-TYPE", "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", format!("\"{}#{action}\"", self.service))
            .body(body);
        let (status, body) = http(request, deadline, token).await?;
        let response = xml::soap_response(&body, action, &self.service)?;
        if !status.is_success() {
            return Err(RemoteError::Service(status.as_u16()));
        }
        Ok(response)
    }
}
impl PortMappingProvider for UpnpGateway {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        lease: Duration,
        deadline: Instant,
        token: &'a CancellationToken,
    ) -> MappingFuture<'a, SocketAddr> {
        Box::pin(async move {
            if local.ip() != IpAddr::V4(self.interface)
                || !usable(local)
                || lease.as_secs() == 0
                || lease.as_secs() > 120
            {
                return Err(RemoteError::Config("UPnP本地端口/租期"));
            }
            let nodes = self
                .soap("GetExternalIPAddress", "", deadline, token)
                .await?;
            let ip: IpAddr = nodes
                .field("NewExternalIPAddress")?
                .parse()
                .map_err(|_| RemoteError::Invalid("UPnP外部IP"))?;
            let external = SocketAddr::new(ip, local.port());
            if !usable(external) || !external.is_ipv4() {
                return Err(RemoteError::Invalid("UPnP外部地址"));
            }
            let parameters=format!("{}<NewInternalPort>{}</NewInternalPort><NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>PSRC Remote Play</NewPortMappingDescription><NewLeaseDuration>{}</NewLeaseDuration>",port_parameters(local),local.port(),local.ip(),lease.as_secs());
            self.soap("AddPortMapping", &parameters, deadline, token)
                .await?;
            Ok(external)
        })
    }
    fn delete(&self, local: SocketAddr, deadline: Instant) -> MappingFuture<'_, ()> {
        Box::pin(async move {
            if local.ip() != IpAddr::V4(self.interface) {
                return Err(RemoteError::Identity);
            }
            let token = CancellationToken::default();
            let parameters = port_parameters(local);
            let nodes = match self
                .soap("GetSpecificPortMappingEntry", &parameters, deadline, &token)
                .await
            {
                Err(RemoteError::Gateway(714)) => return Ok(()),
                other => other?,
            };
            if nodes.field("NewInternalClient")? != local.ip().to_string()
                || nodes.field("NewInternalPort")? != local.port().to_string()
            {
                return Err(RemoteError::Identity);
            }
            match self
                .soap("DeletePortMapping", &parameters, deadline, &token)
                .await
            {
                Ok(_) | Err(RemoteError::Gateway(714)) => Ok(()),
                Err(error) => Err(error),
            }
        })
    }
}
fn port_parameters(local: SocketAddr) -> String {
    format!("<NewRemoteHost></NewRemoteHost><NewExternalPort>{}</NewExternalPort><NewProtocol>UDP</NewProtocol>",local.port())
}
fn validate_location(location: &Url, source: IpAddr) -> Result<()> {
    let host = location
        .host_str()
        .and_then(|host| host.parse::<IpAddr>().ok());
    if location.scheme() != "http"
        || !location.username().is_empty()
        || location.password().is_some()
        || location.fragment().is_some()
        || host != Some(source)
        || !local_ip(source)
        || !usable(SocketAddr::new(
            source,
            location.port_or_known_default().unwrap_or(0),
        ))
    {
        return Err(RemoteError::Invalid("UPnP局域网来源"));
    }
    Ok(())
}
fn ssdp_location(bytes: &[u8], source: SocketAddr) -> Result<Url> {
    if bytes.len() > 4096 {
        return Err(RemoteError::ReceiveWindow);
    }
    let response = std::str::from_utf8(bytes).map_err(|_| RemoteError::Invalid("SSDP文本"))?;
    let mut lines = response.split("\r\n");
    let status = lines.next().ok_or(RemoteError::Invalid("SSDP状态"))?;
    if !status.starts_with("HTTP/1.1 200 ") {
        return Err(RemoteError::Invalid("SSDP状态"));
    }
    let mut location = None;
    for line in lines.take(64) {
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(RemoteError::Invalid("SSDP头"))?;
        if name.eq_ignore_ascii_case("location") {
            if location.is_some() {
                return Err(RemoteError::Invalid("SSDP重复LOCATION"));
            }
            location =
                Some(Url::parse(value.trim()).map_err(|_| RemoteError::Invalid("SSDP LOCATION"))?);
        }
    }
    let location = location.ok_or(RemoteError::Invalid("SSDP缺少LOCATION"))?;
    validate_location(&location, source.ip())?;
    Ok(location)
}
async fn http(
    request: reqwest::RequestBuilder,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<(reqwest::StatusCode, Vec<u8>)> {
    bounded(
        async {
            let mut response = request
                .send()
                .await
                .map_err(|_| RemoteError::PsnTransport("UPnP HTTP"))?;
            let status = response.status();
            let mut bytes = Vec::new();
            if response.content_length().is_some_and(|n| n > 65536) {
                return Err(RemoteError::ReceiveWindow);
            }
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| RemoteError::PsnTransport("UPnP body"))?
            {
                if bytes.len() + chunk.len() > 65536 {
                    return Err(RemoteError::ReceiveWindow);
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok((status, bytes))
        },
        deadline,
        token,
    )
    .await
}
