use app_core::CancellationToken;
use psengine_remote::{holepunch::stun::*, RemoteError};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    task::{JoinHandle, JoinSet},
};

struct ListServer {
    url: String,
    requests: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}
impl ListServer {
    async fn new(status: u16, body: String, delay: Duration, length: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/nodes", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                connections.spawn(async move {
                    let mut request = Vec::new();
                    let mut bytes = [0; 1024];
                    while !request.ends_with(b"\r\n\r\n") {
                        let size = stream.read(&mut bytes).await.unwrap();
                        if size == 0 {
                            return;
                        }
                        request.extend_from_slice(&bytes[..size]);
                    }
                    let size = if length {
                        format!("Content-Length: {}\r\n", body.len())
                    } else {
                        String::new()
                    };
                    let headers =
                        format!("HTTP/1.1 {status} Test\r\n{size}Connection: close\r\n\r\n");
                    if stream.write_all(headers.as_bytes()).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(delay).await;
                    let _ = stream.write_all(body.as_bytes()).await;
                });
                while connections.try_join_next().is_some() {}
            }
        });
        Self {
            url,
            requests,
            task,
        }
    }
    fn config(&self) -> StunConfig {
        StunConfig {
            discovery_url: Some(self.url.clone()),
            ..Default::default()
        }
    }
    async fn stop(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}
fn end() -> Instant {
    Instant::now() + Duration::from_secs(1)
}

#[tokio::test]
async fn online_nodes_are_validated_deduplicated_cached_and_prioritized() {
    let server = ListServer::new(200, "# comment\ninvalid\nBAD_HOST:3478\nexample.org:0\n0.0.0.0:3478\n239.1.1.1:3478\nSTUN.EXAMPLE.ORG:3478\nstun.example.org:3478\n[2001:db8::1]:19302\n".into(), Duration::ZERO, true).await;
    let config = server.config();
    let token = CancellationToken::default();
    let discovered = with_discovery(&config, end(), &token).await.unwrap();
    assert_eq!(
        discovered.servers[0],
        StunServer {
            host: "stun.example.org".into(),
            port: 3478
        }
    );
    assert_eq!(
        discovered.servers[1],
        StunServer {
            host: "2001:db8::1".into(),
            port: 19302
        }
    );
    assert_eq!(&discovered.servers[2..], &config.servers);
    assert!(discovered.discovery_url.is_none());
    assert_eq!(
        with_discovery(&config, end(), &token)
            .await
            .unwrap()
            .servers,
        discovered.servers
    );
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    server.stop().await;
}

#[tokio::test]
async fn failed_invalid_and_oversized_lists_use_cached_builtin_fallback() {
    for (status, body, length) in [
        (503, String::new(), true),
        (200, "invalid\n0.0.0.0:3478\n".into(), true),
        (200, "x".repeat(65537), true),
        (200, "x".repeat(65537), false),
    ] {
        let server = ListServer::new(status, body, Duration::ZERO, length).await;
        let config = server.config();
        let token = CancellationToken::default();
        for _ in 0..2 {
            assert_eq!(
                with_discovery(&config, end(), &token)
                    .await
                    .unwrap()
                    .servers,
                config.servers
            );
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        server.stop().await;
    }
}

#[tokio::test]
async fn slow_list_body_preserves_cancellation_and_parent_deadline() {
    let server = ListServer::new(
        200,
        "stun.example.org:3478\n".into(),
        Duration::from_secs(3),
        true,
    )
    .await;
    let config = server.config();
    let token = CancellationToken::default();
    let cancel = token.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel.cancel();
    });
    assert!(matches!(
        with_discovery(&config, end(), &token).await,
        Err(RemoteError::Cancelled)
    ));
    task.await.unwrap();
    assert!(matches!(
        with_discovery(
            &config,
            Instant::now() + Duration::from_millis(30),
            &CancellationToken::default()
        )
        .await,
        Err(RemoteError::Timeout(_))
    ));
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);
    server.stop().await;
}

#[tokio::test]
async fn unreachable_online_nodes_leave_time_for_builtin_sampling() {
    let blackhole = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let fallback = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let fallback_address = fallback.local_addr().unwrap();
    let server = ListServer::new(
        200,
        format!("{}\n", blackhole.local_addr().unwrap()),
        Duration::ZERO,
        true,
    )
    .await;
    let config = StunConfig {
        servers: vec![StunServer {
            host: fallback_address.ip().to_string(),
            port: fallback_address.port(),
        }],
        observation_timeout: Duration::from_millis(120),
        ..server.config()
    };
    let token = CancellationToken::default();
    let effective = with_discovery(&config, end(), &token).await.unwrap();
    let task = tokio::spawn(async move {
        let mut request = [0; 64];
        let (_, client) = fallback.recv_from(&mut request).await.unwrap();
        let mut response = vec![1, 1, 0, 12];
        response.extend_from_slice(&request[4..20]);
        response.extend_from_slice(&[0, 1, 0, 8, 0, 1]);
        response.extend_from_slice(&client.port().to_be_bytes());
        response.extend_from_slice(&[127, 0, 0, 1]);
        fallback.send_to(&response, client).await.unwrap();
    });
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let parent = end();
    let result = observe(&socket, &effective, parent, &token).await.unwrap();
    assert_eq!(result.failed, 1);
    assert_eq!(result.samples.len(), 1);
    assert_eq!(result.samples[0].server, fallback_address);
    assert!(Instant::now() < parent);
    task.await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn blackhole_sampling_obeys_short_observation_window() {
    let blackhole = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = blackhole.local_addr().unwrap();
    let config = StunConfig {
        servers: vec![StunServer {
            host: address.ip().to_string(),
            port: address.port(),
        }],
        discovery_url: None,
        observation_timeout: Duration::from_millis(60),
        ..Default::default()
    };
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let parent = end();
    let result = observe(&socket, &config, parent, &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(result.failed, 1);
    assert!(result.samples.is_empty());
    assert!(parent.saturating_duration_since(Instant::now()) > Duration::from_millis(500));
}

#[test]
fn discovery_requires_https_with_local_http_test_support() {
    for value in [
        "http://example.org/list",
        "ftp://example.org/list",
        "https://user:pass@example.org/list",
        "https://example.org/list#fragment",
    ] {
        assert!(StunConfig {
            discovery_url: Some(value.into()),
            ..Default::default()
        }
        .validate()
        .is_err());
    }
}
