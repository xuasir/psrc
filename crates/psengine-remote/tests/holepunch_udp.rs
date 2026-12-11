use app_core::CancellationToken;
use psengine_remote::{
    holepunch::{stun::*, *},
    signaling::*,
    RemoteError,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, task::JoinHandle};
fn end() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
fn config() -> HolePunchConfig {
    HolePunchConfig {
        stun: StunConfig {
            discovery_url: None,
            servers: vec![],
            ..Default::default()
        },
        retry_interval: Duration::from_millis(15),
        reverse_timeout: Duration::from_millis(70),
        attempts: 8,
        ..Default::default()
    }
}
fn description(identity: &ProbeIdentity, address: SocketAddr) -> ConnectionDescription {
    ConnectionDescription {
        sid: identity.sid,
        peer_sid: 0,
        key: zeroize::Zeroizing::new([0; 16]),
        nat_type: 2,
        candidates: vec![Candidate {
            kind: CandidateKind::Stun,
            address,
            mapped: SocketAddr::new(address.ip(), 0),
        }],
        route_mac: None,
        peer: None,
        hashed_id: identity.hashed_id.clone(),
    }
}
async fn peer(socket: UdpSocket, derived: Option<UdpSocket>, reverse: bool) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut bytes = [0; 2048];
        let (size, client) = socket.recv_from(&mut bytes).await.unwrap();
        let request = ProbePacket::parse(&bytes[..size]).unwrap();
        let output = derived.as_ref().unwrap_or(&socket);
        let mut forged = request.response(client).unwrap().encode();
        forged[4] ^= 1;
        output.send_to(&forged, client).await.unwrap();
        let response = request.response(client).unwrap().encode();
        output.send_to(&response, client).await.unwrap();
        if reverse {
            tokio::time::sleep(Duration::from_millis(12)).await;
            let request =
                ProbePacket::request(&request.peer, &request.sender, [9, 8, 7, 6, 5]).encode();
            output.send_to(&request, client).await.unwrap();
            loop {
                let (size, _) = output.recv_from(&mut bytes).await.unwrap();
                let packet = ProbePacket::parse(&bytes[..size]).unwrap();
                if packet.kind == ProbeKind::Response {
                    assert_eq!(packet.request, [9, 8, 7, 6, 5]);
                    break;
                }
            }
            let (size, source) = output.recv_from(&mut bytes).await.unwrap();
            assert_eq!(&bytes[..size], b"handoff");
            output.send_to(b"ready", source).await.unwrap();
        }
    })
}
#[tokio::test]
async fn ipv4_ipv6_bidirectional_and_derived_keep_original_socket() {
    for ip in ["127.0.0.1", "::1"] {
        let ip: IpAddr = ip.parse().unwrap();
        let local = ProbeIdentity::random().unwrap();
        let remote = ProbeIdentity::random().unwrap();
        let host = UdpSocket::bind(SocketAddr::new(ip, 0)).await.unwrap();
        let announced = host.local_addr().unwrap();
        let derived = UdpSocket::bind(SocketAddr::new(ip, 0)).await.unwrap();
        let actual = derived.local_addr().unwrap();
        let task = peer(host, Some(derived), true).await;
        let config = config();
        let token = CancellationToken::default();
        let prepared = PreparedCandidates::prepare(local, vec![ip], &config, None, end(), &token)
            .await
            .unwrap();
        let original = prepared.description().candidates[0].address;
        let selected = prepared
            .punch(&description(&remote, announced), &config, end(), &token)
            .await
            .unwrap();
        assert_eq!(selected.socket().local_addr().unwrap(), original);
        assert_eq!(selected.socket().peer_addr().unwrap(), actual);
        assert_eq!(selected.proof().candidate().kind, CandidateKind::Derived);
        assert_eq!(selected.proof().candidate().mapped, original);
        assert_eq!(selected.stats.derived, 1);
        assert!(selected.stats.discarded >= 1);
        selected.socket().send(b"handoff").await.unwrap();
        let mut bytes = [0; 10];
        let size = selected.socket().recv(&mut bytes).await.unwrap();
        assert_eq!(&bytes[..size], b"ready");
        task.await.unwrap();
        selected.close().await.unwrap();
        assert!(UdpSocket::bind(original).await.is_ok());
    }
}
#[tokio::test]
async fn nat_derived_source_survives_full_advertised_candidate_budget() {
    let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let announced = host.local_addr().unwrap();
    let derived = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let actual = derived.local_addr().unwrap();
    let mut other_hosts = Vec::new();
    let identity = ProbeIdentity::random().unwrap();
    let remote = ProbeIdentity::random().unwrap();
    let mut remote_description = description(&remote, announced);
    for _ in 0..3 {
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut candidate = remote_description.candidates[0].clone();
        candidate.address = other.local_addr().unwrap();
        remote_description.candidates.push(candidate);
        other_hosts.push(other);
    }
    let config = HolePunchConfig {
        max_targets: 4,
        derived: 1,
        ..config()
    };
    let task = peer(host, Some(derived), true).await;
    let token = CancellationToken::default();
    let prepared =
        PreparedCandidates::prepare(identity, vec![announced.ip()], &config, None, end(), &token)
            .await
            .unwrap();
    let selected = prepared
        .punch(&remote_description, &config, end(), &token)
        .await
        .unwrap();
    assert_eq!(selected.socket().peer_addr().unwrap(), actual);
    assert_eq!(selected.stats.derived, 1);
    selected.socket().send(b"handoff").await.unwrap();
    let mut bytes = [0; 8];
    selected.socket().recv(&mut bytes).await.unwrap();
    task.await.unwrap();
    selected.close().await.unwrap();
}

#[tokio::test]
async fn nat_response_from_another_advertised_address_matches_sent_request() {
    let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let announced = host.local_addr().unwrap();
    let rewritten = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let actual = rewritten.local_addr().unwrap();
    let task = peer(host, Some(rewritten), true).await;
    let remote = ProbeIdentity::random().unwrap();
    let mut remote_description = description(&remote, announced);
    let mut candidate = remote_description.candidates[0].clone();
    candidate.address = actual;
    remote_description.candidates.push(candidate);
    let config = config();
    let token = CancellationToken::default();
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec![announced.ip()],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    let selected = prepared
        .punch(&remote_description, &config, end(), &token)
        .await
        .unwrap();
    assert_eq!(selected.socket().peer_addr().unwrap(), actual);
    assert_eq!(selected.stats.derived, 0);
    selected.socket().send(b"handoff").await.unwrap();
    let mut bytes = [0; 8];
    selected.socket().recv(&mut bytes).await.unwrap();
    task.await.unwrap();
    selected.close().await.unwrap();
}

#[tokio::test]
async fn one_way_timeout_cancellation_and_port_cleanup() {
    let config = config();
    let ip = "127.0.0.1".parse().unwrap();
    let remote = ProbeIdentity::random().unwrap();
    let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = host.local_addr().unwrap();
    let task = peer(host, None, false).await;
    let token = CancellationToken::default();
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec![ip],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    let original = prepared.description().candidates[0].address;
    let result = prepared
        .punch(&description(&remote, address), &config, end(), &token)
        .await;
    assert!(matches!(result, Err(RemoteError::Timeout(_))));
    task.await.unwrap();
    assert!(UdpSocket::bind(original).await.is_ok());
    let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec![ip],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    let original = prepared.description().candidates[0].address;
    let remote_description = description(&remote, host.local_addr().unwrap());
    let (result, _) = tokio::join!(
        prepared.punch(&remote_description, &config, end(), &token),
        async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            token.cancel();
        }
    );
    assert!(matches!(result, Err(RemoteError::Cancelled)));
    assert!(UdpSocket::bind(original).await.is_ok());
}
#[tokio::test]
async fn stun_retries_and_rejects_source_and_transaction() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = server.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut request = [0; 64];
        let (size, source) = server.recv_from(&mut request).await.unwrap();
        assert_eq!(size, 20);
        let first = request[..20].to_vec();
        let (size, client) = server.recv_from(&mut request).await.unwrap();
        assert_eq!(&request[..size], first);
        assert_eq!(source, client);
        let mut response = vec![1, 1, 0, 12];
        response.extend_from_slice(&request[4..20]);
        response.extend_from_slice(&[0, 0x20, 0, 8, 0, 1]);
        response.extend_from_slice(&(client.port() ^ 0x2112).to_be_bytes());
        for (i, b) in [127, 0, 0, 1].iter().enumerate() {
            response.push(b ^ COOKIE[i]);
        }
        let wrong = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        wrong.send_to(&response, client).await.unwrap();
        let mut bad = response.clone();
        bad[8] ^= 1;
        server.send_to(&bad, client).await.unwrap();
        server.send_to(&response, client).await.unwrap();
    });
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let config = StunConfig {
        discovery_url: None,
        servers: vec![StunServer {
            host: address.ip().to_string(),
            port: address.port(),
        }],
        retry_interval: Duration::from_millis(15),
        server_timeout: Duration::from_millis(150),
        ..Default::default()
    };
    let observation = observe(&socket, &config, end(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(observation.samples[0].mapped, socket.local_addr().unwrap());
    assert_eq!(observation.discarded, 2);
    task.await.unwrap();
}
struct MappingMock {
    added: AtomicUsize,
    deleted: AtomicUsize,
    fail: bool,
}
#[derive(Default)]
struct SlowMapping {
    added: std::sync::Mutex<Vec<SocketAddr>>,
    deleted: std::sync::Mutex<Vec<SocketAddr>>,
}
impl PortMappingProvider for SlowMapping {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        _: Duration,
        _: Instant,
        _: &'a CancellationToken,
    ) -> MappingFuture<'a, SocketAddr> {
        Box::pin(async move {
            self.added.lock().unwrap().push(local);
            Ok(local)
        })
    }
    fn delete(&self, local: SocketAddr, _: Instant) -> MappingFuture<'_, ()> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.deleted.lock().unwrap().push(local);
            Ok(())
        })
    }
}
#[tokio::test]
async fn partial_gather_failure_awaits_existing_mapping_release() {
    let mapping = Arc::new(SlowMapping::default());
    let result = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec!["127.0.0.1".parse().unwrap(), "192.0.2.1".parse().unwrap()],
        &config(),
        Some(mapping.clone()),
        end(),
        &CancellationToken::default(),
    )
    .await;
    assert!(matches!(result, Err(RemoteError::Io(_))));
    let added = mapping.added.lock().unwrap().clone();
    assert_eq!(added.len(), 1);
    assert_eq!(*mapping.deleted.lock().unwrap(), added);
    UdpSocket::bind(added[0]).await.unwrap();
}
#[tokio::test]
async fn punch_timeout_and_cancel_await_partial_mapping_and_both_sockets() {
    for cancelled in [false, true] {
        let mapping = Arc::new(SlowMapping::default());
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let remote = description(
            &ProbeIdentity::random().unwrap(),
            host.local_addr().unwrap(),
        );
        let config = HolePunchConfig {
            attempts: 3,
            ..config()
        };
        let token = CancellationToken::default();
        let prepared = PreparedCandidates::prepare(
            ProbeIdentity::random().unwrap(),
            vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()],
            &config,
            Some(mapping.clone()),
            end(),
            &token,
        )
        .await
        .unwrap();
        let locals = prepared
            .description()
            .candidates
            .into_iter()
            .filter(|candidate| candidate.kind == CandidateKind::Local)
            .map(|candidate| candidate.address)
            .collect::<Vec<_>>();
        let (result, _) = tokio::join!(prepared.punch(&remote, &config, end(), &token), async {
            if cancelled {
                tokio::time::sleep(Duration::from_millis(15)).await;
                token.cancel();
            }
        });
        if cancelled {
            assert!(matches!(result, Err(RemoteError::Cancelled)));
        } else {
            assert!(matches!(result, Err(RemoteError::Timeout(_))));
        }
        let added = mapping.added.lock().unwrap().clone();
        let deleted = mapping.deleted.lock().unwrap().clone();
        assert_eq!(added.len(), 1);
        assert_eq!(deleted.len(), 1);
        for address in added {
            assert!(deleted.contains(&address));
        }
        assert_eq!(locals.len(), 2);
        for address in locals {
            UdpSocket::bind(address).await.unwrap();
        }
    }
}
impl PortMappingProvider for MappingMock {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        lease: Duration,
        _: Instant,
        _: &'a CancellationToken,
    ) -> MappingFuture<'a, SocketAddr> {
        Box::pin(async move {
            assert_eq!(lease.as_secs(), 120);
            self.added.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                Err(RemoteError::PsnTransport("mapping reply lost"))
            } else {
                Ok(SocketAddr::new(
                    "203.0.113.5".parse().unwrap(),
                    local.port(),
                ))
            }
        })
    }
    fn delete(&self, _: SocketAddr, _: Instant) -> MappingFuture<'_, ()> {
        Box::pin(async move {
            self.deleted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
}
#[tokio::test]
async fn optional_mapping_ownership_and_uncertain_response_cleanup() {
    for fail in [false, true] {
        let provider = Arc::new(MappingMock {
            added: AtomicUsize::new(0),
            deleted: AtomicUsize::new(0),
            fail,
        });
        let config = config();
        let prepared = PreparedCandidates::prepare(
            ProbeIdentity::random().unwrap(),
            vec!["127.0.0.1".parse().unwrap()],
            &config,
            Some(provider.clone()),
            end(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
        assert_eq!(prepared.stats.mapping_failed, usize::from(fail));
        let original = prepared
            .description()
            .candidates
            .iter()
            .find(|c| c.kind == CandidateKind::Local)
            .unwrap()
            .address;
        prepared.close().await.unwrap();
        assert_eq!(provider.added.load(Ordering::SeqCst), 1);
        assert_eq!(provider.deleted.load(Ordering::SeqCst), 1);
        assert!(UdpSocket::bind(original).await.is_ok());
    }
}
#[tokio::test]
async fn random_nat_reserves_bounded_real_ports() {
    let mut servers = Vec::new();
    let mut tasks = Vec::new();
    for port in [10000u16, 10003, 10009] {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        servers.push(StunServer {
            host: address.ip().to_string(),
            port: address.port(),
        });
        tasks.push(tokio::spawn(async move {
            let mut request = [0; 64];
            loop {
                let (_, client) = server.recv_from(&mut request).await.unwrap();
                let mut response = vec![1, 1, 0, 12];
                response.extend_from_slice(&request[4..20]);
                response.extend_from_slice(&[0, 1, 0, 8, 0, 1]);
                response.extend_from_slice(&port.to_be_bytes());
                response.extend_from_slice(&[203, 0, 113, 5]);
                server.send_to(&response, client).await.unwrap();
            }
        }));
    }
    let config = HolePunchConfig {
        max_sockets: 3,
        stun: StunConfig {
            discovery_url: None,
            servers,
            retry_interval: Duration::from_millis(10),
            ..Default::default()
        },
        ..config()
    };
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec!["127.0.0.1".parse().unwrap()],
        &config,
        None,
        end(),
        &CancellationToken::default(),
    )
    .await
    .unwrap();
    assert_eq!(prepared.stats.allocation, vec![PortAllocation::Random]);
    assert_eq!(prepared.stats.sockets, 3);
    let announced = prepared
        .description()
        .candidates
        .into_iter()
        .filter(|c| c.kind == CandidateKind::Local)
        .map(|c| c.address)
        .collect::<Vec<_>>();
    assert_eq!(announced.len(), 1);
    let locals = prepared.local_addresses().collect::<Vec<_>>();
    assert_eq!(locals.len(), 3);
    prepared.close().await.unwrap();
    for local in locals {
        assert!(UdpSocket::bind(local).await.is_ok());
    }
    for task in tasks {
        task.abort();
        let _ = task.await;
    }
}
#[tokio::test]
async fn unrelated_packet_flood_has_fixed_receive_budget() {
    let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let remote = description(
        &ProbeIdentity::random().unwrap(),
        host.local_addr().unwrap(),
    );
    let task = tokio::spawn(async move {
        let mut bytes = [0; 128];
        let (_, source) = host.recv_from(&mut bytes).await.unwrap();
        for _ in 0..100 {
            host.send_to(&[0; 88], source).await.unwrap();
        }
    });
    let config = HolePunchConfig {
        max_packets: 64,
        ..config()
    };
    let token = CancellationToken::default();
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec!["127.0.0.1".parse().unwrap()],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    let original = prepared.description().candidates[0].address;
    assert!(matches!(
        prepared.punch(&remote, &config, end(), &token).await,
        Err(RemoteError::ReceiveWindow)
    ));
    task.await.unwrap();
    assert!(UdpSocket::bind(original).await.is_ok());
}
#[tokio::test]
async fn unreachable_ipv6_candidate_preserves_other_viable_addresses() {
    let host = UdpSocket::bind("[::1]:0").await.unwrap();
    let address = host.local_addr().unwrap();
    let task = peer(host, None, true).await;
    let identity = ProbeIdentity::random().unwrap();
    let remote = ProbeIdentity::random().unwrap();
    let mut description = description(&remote, address);
    description.candidates.insert(
        0,
        Candidate {
            kind: CandidateKind::Local,
            address: "[fe80::1]:40000".parse().unwrap(),
            mapped: "[::]:0".parse().unwrap(),
        },
    );
    let config = config();
    let token = CancellationToken::default();
    let prepared = PreparedCandidates::prepare(
        identity,
        vec!["::1".parse().unwrap()],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    let selected = prepared
        .punch(&description, &config, end(), &token)
        .await
        .unwrap();
    assert_eq!(selected.socket().peer_addr().unwrap(), address);
    // 操作系统可直接报错或先接收UDP发送；两种结果都继续可达候选。
    assert!(selected.stats.sent + selected.stats.failed_sends >= 2);
    selected.socket().send(b"handoff").await.unwrap();
    let mut bytes = [0; 8];
    selected.socket().recv(&mut bytes).await.unwrap();
    task.await.unwrap();
    selected.close().await.unwrap();
}

#[tokio::test]
async fn ipv6_unmapped_candidates_use_ipv4_zero_mapped_addr() {
    let config = config();
    let token = CancellationToken::default();
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec!["::1".parse().unwrap()],
        &config,
        None,
        end(),
        &token,
    )
    .await
    .unwrap();
    for candidate in &prepared.description().candidates {
        assert_eq!(candidate.mapped, "0.0.0.0:0".parse::<SocketAddr>().unwrap());
    }
    prepared.close().await.unwrap();
}

#[tokio::test]
async fn prepare_routes_prefers_ipv4_when_ipv4_route_available() {
    let v4 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let v6 = UdpSocket::bind("[::1]:0").await.unwrap();
    let mut cfg = config();
    cfg.stun.servers = vec![
        StunServer {
            host: v4.local_addr().unwrap().ip().to_string(),
            port: v4.local_addr().unwrap().port(),
        },
        StunServer {
            host: v6.local_addr().unwrap().ip().to_string(),
            port: v6.local_addr().unwrap().port(),
        },
    ];
    cfg.stun.observation_timeout = Duration::from_millis(80);
    cfg.stun.server_timeout = Duration::from_millis(60);
    let prepared = PreparedCandidates::prepare_routes(
        ProbeIdentity::random().unwrap(),
        &cfg,
        None,
        end(),
        &CancellationToken::default(),
    )
    .await
    .unwrap();
    assert!(prepared.local_addresses().all(|addr| addr.is_ipv4()));
    assert!(prepared
        .description()
        .candidates
        .iter()
        .all(|c| c.address.is_ipv4()));
    prepared.close().await.unwrap();
}

#[test]
fn remote_error_psn_reason_classifies_signaling_and_holepunch_failures() {
    assert_eq!(
        RemoteError::SignalRejected(3).psn_reason(),
        Some("signal_rejected")
    );
    assert_eq!(
        RemoteError::Timeout("双向候选探测").psn_reason(),
        Some("holepunch_timeout")
    );
    assert_eq!(
        RemoteError::Invalid("可用主机候选").psn_reason(),
        Some("protocol_invalid")
    );
    assert_eq!(
        RemoteError::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)).psn_reason(),
        Some("socket_io")
    );
}
