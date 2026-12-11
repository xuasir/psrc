//! 推送握手与 PSN HTTP 共用客户端，代理、TLS 和出口规则保持一致。
use super::*;
use tokio_tungstenite::{
    tungstenite::{
        handshake::derive_accept_key,
        protocol::{Role, WebSocketConfig},
    },
    WebSocketStream,
};

impl PsnClient {
    pub(in crate::signaling) async fn open_push(
        &self,
        request: tokio_tungstenite::tungstenite::handshake::client::Request,
        config: WebSocketConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<WebSocketStream<reqwest::Upgraded>> {
        let key = request
            .headers()
            .get("Sec-WebSocket-Key")
            .ok_or(RemoteError::Invalid("推送握手密钥"))?;
        let accept = derive_accept_key(key.as_bytes());
        let mut url = Url::parse(&request.uri().to_string())
            .map_err(|_| RemoteError::Invalid("推送握手URL"))?;
        let scheme = match url.scheme() {
            "wss" => "https",
            "ws" => "http",
            _ => return Err(RemoteError::Invalid("推送握手协议")),
        };
        url.set_scheme(scheme)
            .map_err(|_| RemoteError::Invalid("推送握手协议"))?;
        self.endpoints.validate(&url)?;
        bounded(
            "push_handshake",
            async {
                let mut response = self
                    .client
                    .get(url)
                    .version(reqwest::Version::HTTP_11)
                    .headers(request.headers().clone())
                    .send()
                    .await
                    .map_err(|_| RemoteError::PsnTransport("WebSocket握手"))?;
                let status = response.status().as_u16();
                if status != 101 {
                    self.record_response_failure("push_handshake", &mut response, deadline, token)
                        .await;
                    return Err(RemoteError::Service(status));
                }
                let headers = response.headers();
                let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
                if !value("Upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
                    || !value("Connection").is_some_and(|v| {
                        v.split(',')
                            .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
                    })
                    || value("Sec-WebSocket-Accept") != Some(accept.as_str())
                    || value("Sec-WebSocket-Protocol") != Some("np-pushpacket")
                    || headers.contains_key("Sec-WebSocket-Extensions")
                {
                    return Err(RemoteError::Invalid("推送升级响应"));
                }
                // HTTP 升级保留已缓冲的首个通知；后续帧继续由原 WebSocket 引擎消费。
                let stream = response
                    .upgrade()
                    .await
                    .map_err(|_| RemoteError::PsnTransport("WebSocket升级"))?;
                Ok(WebSocketStream::from_raw_socket(stream, Role::Client, Some(config)).await)
            },
            deadline,
            token,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    struct Credentials;
    impl PsnCredentialProvider for Credentials {
        fn credentials<'a>(
            &'a self,
            _: bool,
            _: Instant,
            _: &'a CancellationToken,
        ) -> CredentialsFuture<'a> {
            Box::pin(async { PsnCredentials::new(1, "fixture-token".into()) })
        }
    }
    fn client(base: &str, transport: Client) -> PsnClient {
        let mut client =
            PsnClient::new(1, Arc::new(Credentials), Endpoints::local(base).unwrap()).unwrap();
        client.client = transport;
        client
    }
    fn request(url: &str) -> tokio_tungstenite::tungstenite::handshake::client::Request {
        let mut request = url.into_client_request().unwrap();
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", "np-pushpacket".parse().unwrap());
        request
    }
    async fn headers(socket: &mut TcpStream) -> String {
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            assert!(bytes.len() < 8192);
            bytes.push(socket.read_u8().await.unwrap());
        }
        String::from_utf8(bytes).unwrap()
    }
    fn upgrade(request: &str) -> String {
        let key = request
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim())
            })
            .unwrap();
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Accept: {}\r\nSec-WebSocket-Protocol: np-pushpacket\r\n\r\n", derive_accept_key(key.as_bytes()))
    }
    // 两个请求到达同一模拟代理；101 与首帧一次写入以验证升级缓冲。
    async fn serve(listener: TcpListener, origin: String) -> Vec<String> {
        let mut captured = Vec::new();
        let (mut socket, _) = listener.accept().await.unwrap();
        captured.push(headers(&mut socket).await);
        let body = format!(r#"{{"fqdn":"{origin}"}}"#);
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        drop(socket);
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = headers(&mut socket).await;
        let mut bytes = upgrade(&request).into_bytes();
        bytes.extend_from_slice(b"\x81\x05first");
        socket.write_all(&bytes).await.unwrap();
        captured.push(request);
        captured
    }
    async fn fetch_and_open(client: &PsnClient) {
        let deadline = Instant::now() + Duration::from_secs(2);
        let token = CancellationToken::default();
        let url = client.push_address(deadline, &token).await.unwrap();
        let mut socket = client
            .open_push(
                request(url.as_str()),
                WebSocketConfig::default(),
                deadline,
                &token,
            )
            .await
            .unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap().into_text().unwrap(),
            "first"
        );
    }
    #[tokio::test]
    async fn http_and_push_share_proxy_and_preserve_first_buffered_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy =
            reqwest::Proxy::all(format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let transport = Client::builder().proxy(proxy).build().unwrap();
        // 原站端口未监听，请求必须通过代理才能成功。
        let origin = "127.0.0.1:1";
        let client = client(&format!("http://{origin}/"), transport);
        let server = tokio::spawn(serve(listener, origin.into()));
        fetch_and_open(&client).await;
        let captured = server.await.unwrap();
        assert!(captured[0].starts_with("GET http://127.0.0.1:1/np/serveraddr?"));
        assert!(captured[1].starts_with("GET http://127.0.0.1:1/np/pushNotification HTTP/1.1"));
    }
    #[tokio::test]
    async fn no_proxy_bypasses_both_http_and_push() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = origin.local_addr().unwrap().to_string();
        let proxy_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        proxy_listener.set_nonblocking(true).unwrap();
        let proxy = reqwest::Proxy::all(format!("http://{}", proxy_listener.local_addr().unwrap()))
            .unwrap()
            .no_proxy(reqwest::NoProxy::from_string("127.0.0.1"));
        let transport = Client::builder().proxy(proxy).build().unwrap();
        let client = client(&format!("http://{address}/"), transport);
        let server = tokio::spawn(serve(origin, address));
        fetch_and_open(&client).await;
        let captured = server.await.unwrap();
        assert!(captured[0].starts_with("GET /np/serveraddr?"));
        assert!(captured[1].starts_with("GET /np/pushNotification HTTP/1.1"));
        assert_eq!(
            proxy_listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    #[tokio::test]
    async fn socks_proxy_carries_http_discovery_and_push_upgrade() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy =
            reqwest::Proxy::all(format!("socks5h://{}", listener.local_addr().unwrap())).unwrap();
        let transport = Client::builder().proxy(proxy).build().unwrap();
        let client = client("http://localhost:12345/", transport);
        let server = tokio::spawn(async move {
            for push in [false, true] {
                let (mut socket, _) = listener.accept().await.unwrap();
                assert_eq!(socket.read_u8().await.unwrap(), 5);
                let methods = socket.read_u8().await.unwrap();
                let mut offered = vec![0; methods as usize];
                socket.read_exact(&mut offered).await.unwrap();
                assert!(offered.contains(&0));
                socket.write_all(&[5, 0]).await.unwrap();
                let mut command = [0; 4];
                socket.read_exact(&mut command).await.unwrap();
                assert_eq!(command, [5, 1, 0, 3]);
                let length = socket.read_u8().await.unwrap();
                let mut destination = vec![0; length as usize];
                socket.read_exact(&mut destination).await.unwrap();
                assert_eq!(destination, b"localhost");
                assert_eq!(socket.read_u16().await.unwrap(), 12345);
                socket
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .unwrap();
                let request = headers(&mut socket).await;
                if push {
                    assert!(request.starts_with("GET /np/pushNotification HTTP/1.1"));
                    let mut bytes = upgrade(&request).into_bytes();
                    bytes.extend_from_slice(b"\x81\x05first");
                    socket.write_all(&bytes).await.unwrap();
                } else {
                    assert!(request.starts_with("GET /np/serveraddr?"));
                    let body = r#"{"fqdn":"localhost:12345"}"#;
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                }
            }
        });
        fetch_and_open(&client).await;
        server.await.unwrap();
    }
    #[tokio::test]
    async fn malformed_upgrade_is_rejected_before_frames_are_read() {
        for (name, value) in [
            ("Upgrade", "h2c"),
            ("Connection", "keep-alive"),
            ("Sec-WebSocket-Accept", "wrong"),
            ("Sec-WebSocket-Protocol", "other"),
            ("Sec-WebSocket-Extensions", "permessage-deflate"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let client = client(
                &format!("http://{address}/"),
                Client::builder().no_proxy().build().unwrap(),
            );
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let request = headers(&mut socket).await;
                let mut response = upgrade(&request)
                    .lines()
                    .filter(|line| !line.starts_with(&format!("{name}:")) && !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                response.push_str(&format!("\r\n{name}: {value}\r\n\r\n"));
                socket.write_all(response.as_bytes()).await.unwrap();
            });
            let result = client
                .open_push(
                    request(&format!("ws://{address}/np/pushNotification")),
                    WebSocketConfig::default(),
                    Instant::now() + Duration::from_secs(2),
                    &CancellationToken::default(),
                )
                .await;
            assert!(
                matches!(result, Err(RemoteError::Invalid("推送升级响应"))),
                "{name}"
            );
            server.await.unwrap();
        }
    }
    #[tokio::test]
    async fn cancelling_stalled_handshake_closes_the_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = client(
            &format!("http://{address}/"),
            Client::builder().no_proxy().build().unwrap(),
        );
        let token = CancellationToken::default();
        let stopped = token.clone();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            headers(&mut socket).await;
            stopped.cancel();
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), socket.read_u8())
                    .await
                    .unwrap()
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::UnexpectedEof
            );
        });
        let result = client
            .open_push(
                request(&format!("ws://{address}/np/pushNotification")),
                WebSocketConfig::default(),
                Instant::now() + Duration::from_secs(2),
                &token,
            )
            .await;
        assert!(matches!(result, Err(RemoteError::Cancelled)));
        server.await.unwrap();
    }
}
