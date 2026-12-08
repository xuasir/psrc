mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use psengine_remote::{
    holepunch::{stun::*, *},
    signaling::*,
    RemoteError,
};
use psn_support::{config as signal_config, deadline, local_description, Mock, Mode};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::UdpSocket, task::JoinHandle};

// 回收后立刻重绑251个端口，串行避免其他用例的临时端口分配抢占。
static PORT_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct NatStun {
    servers: Vec<StunServer>,
    requests: Arc<AtomicUsize>,
    tasks: Vec<JoinHandle<()>>,
}
impl NatStun {
    async fn new(ports: &[u16]) -> Self {
        let requests = Arc::new(AtomicUsize::new(0));
        let mut servers = Vec::new();
        let mut tasks = Vec::new();
        for &port in ports {
            let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let address = socket.local_addr().unwrap();
            servers.push(StunServer {
                host: address.ip().to_string(),
                port: address.port(),
            });
            let count = requests.clone();
            tasks.push(tokio::spawn(async move {
                let mut request = [0; 64];
                loop {
                    let (_, client) = socket.recv_from(&mut request).await.unwrap();
                    count.fetch_add(1, Ordering::SeqCst);
                    let mut response = vec![1, 1, 0, 12];
                    response.extend_from_slice(&request[4..20]);
                    response.extend_from_slice(&[0, 1, 0, 8, 0, 1]);
                    response.extend_from_slice(&port.to_be_bytes());
                    response.extend_from_slice(&[203, 0, 113, 5]);
                    socket.send_to(&response, client).await.unwrap();
                }
            }));
        }
        Self {
            servers,
            requests,
            tasks,
        }
    }
    fn config(&self) -> HolePunchConfig {
        HolePunchConfig {
            stun: StunConfig {
                servers: self.servers.clone(),
                discovery_url: None,
                ..Default::default()
            },
            random_targets: 0,
            retry_interval: Duration::from_millis(20),
            reverse_timeout: Duration::from_millis(80),
            ..Default::default()
        }
    }
    async fn stop(mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
    }
}
impl Drop for NatStun {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
async fn prepare(identity: ProbeIdentity, config: &HolePunchConfig) -> PreparedCandidates {
    PreparedCandidates::prepare(
        identity,
        vec!["127.0.0.1".parse().unwrap()],
        config,
        None,
        deadline(),
        &CancellationToken::default(),
    )
    .await
    .unwrap()
}
async fn assert_released(addresses: &[SocketAddr]) {
    // 同时重新持有全部端口，验证额外 socket 和主 socket 均已回收。
    let mut rebound = Vec::new();
    for &address in addresses {
        rebound.push(UdpSocket::bind(address).await.unwrap());
    }
}

#[tokio::test]
async fn rewritten_stable_mapping_honors_force_and_announces_75_ports() {
    let _guard = PORT_TESTS.lock().await;
    let stun = NatStun::new(&[40000, 40000, 40000]).await;
    for force in [false, true] {
        let mut config = stun.config();
        config.force_port_guessing = force;
        let prepared = prepare(ProbeIdentity::random().unwrap(), &config).await;
        assert_eq!(prepared.stats.allocation, vec![PortAllocation::Stable]);
        assert_eq!(prepared.stats.port_guessing, force);
        assert_eq!(prepared.stats.probe_sockets, if force { 250 } else { 0 });
        let addresses = prepared.local_addresses().collect::<Vec<_>>();
        assert_eq!(addresses.len(), if force { 251 } else { 1 });
        let description = prepared.description();
        let ports = description
            .candidates
            .iter()
            .filter(|c| c.kind == CandidateKind::Stun)
            .map(|c| c.address)
            .collect::<Vec<_>>();
        let expected = if force {
            neighboring_ports("203.0.113.5:40000".parse().unwrap(), 75)
        } else {
            vec!["203.0.113.5:40000".parse().unwrap()]
        };
        assert_eq!(ports, expected);
        assert_eq!(
            description
                .candidates
                .iter()
                .filter(|c| c.kind == CandidateKind::Local)
                .count(),
            1
        );
        let message = SessionMessage {
            action: Action::Offer,
            request_id: 1,
            error: 0,
            connection: Some(description),
        };
        assert_eq!(
            SessionMessage::parse(&message.payload().unwrap()).unwrap(),
            message
        );
        prepared.close().await.unwrap();
        assert_released(&addresses).await;
    }
    assert_eq!(
        stun.requests.load(Ordering::SeqCst),
        6,
        "额外 socket 沿用主接口采样"
    );
    stun.stop().await;
}

#[tokio::test]
async fn last_probe_socket_preserves_port_ttl_and_two_round_psn_proof() {
    let _guard = PORT_TESTS.lock().await;
    let stun = NatStun::new(&[40000, 40003, 40009]).await;
    let config = stun.config();
    let identity = ProbeIdentity::random().unwrap();
    let expected_ttl = UdpSocket::bind("127.0.0.1:0").await.unwrap().ttl().unwrap();
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        signal_config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    let mut prepared = Vec::new();
    let mut all_addresses = Vec::new();
    let mut descriptions = Vec::new();
    let mut peers = Vec::new();
    let remote_identity = ProbeIdentity::random().unwrap();
    for _ in 0..2 {
        let candidates = prepare(identity.clone(), &config).await;
        assert_eq!(candidates.stats.probe_sockets, 250);
        let addresses = candidates.local_addresses().collect::<Vec<_>>();
        let selected = *addresses.last().unwrap();
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let remote_identity = remote_identity.clone();
        let mut description = local_description();
        description.sid = remote_identity.sid;
        description.hashed_id = remote_identity.hashed_id.clone();
        description.candidates = vec![Candidate {
            kind: CandidateKind::Stun,
            address: host.local_addr().unwrap(),
            mapped: "0.0.0.0:0".parse().unwrap(),
        }];
        descriptions.push(description);
        let local_identity = identity.clone();
        peers.push(tokio::spawn(async move {
            let mut bytes = [0; 2048];
            loop {
                let (size, source) = host.recv_from(&mut bytes).await.unwrap();
                if source != selected {
                    continue;
                }
                let packet = ProbePacket::parse(&bytes[..size]).unwrap();
                assert!(packet.matches(&remote_identity, &local_identity));
                let reverse =
                    ProbePacket::request(&remote_identity, &local_identity, [1, 2, 3, 4, 5]);
                host.send_to(&reverse.encode(), source).await.unwrap();
                host.send_to(&packet.response(source).unwrap().encode(), source)
                    .await
                    .unwrap();
                break;
            }
            loop {
                let (size, source) = host.recv_from(&mut bytes).await.unwrap();
                if source == selected && &bytes[..size] == b"handoff" {
                    host.send_to(b"ready", source).await.unwrap();
                    break;
                }
            }
        }));
        prepared.push(candidates);
        all_addresses.push(addresses);
    }
    server.set_udp(descriptions);
    session.start(deadline(), &token).await.unwrap();
    let control_anchor = prepared[0]
        .description()
        .candidates
        .into_iter()
        .find(|c| c.kind == CandidateKind::Local)
        .unwrap();
    let control = session
        .establish_prepared_udp(
            RemotePort::Control,
            prepared.remove(0),
            &config,
            deadline(),
            &token,
        )
        .await
        .unwrap();
    let data_prepared = prepared.remove(0);
    let mut data_description = data_prepared.description();
    // 保持相同双方身份并复用控制公告锚点，确认克隆证明也只能消费一次。
    data_description.candidates.push(control_anchor);
    let reused = control.proof().clone();
    let remote = session
        .offer(RemotePort::Data, data_description, deadline(), &token)
        .await
        .unwrap();
    assert!(matches!(
        session
            .accept_verified(RemotePort::Data, &reused, deadline(), &token)
            .await,
        Err(RemoteError::Identity)
    ));
    let data = data_prepared
        .punch(&remote, &config, deadline(), &token)
        .await
        .unwrap();
    session
        .accept_verified(RemotePort::Data, data.proof(), deadline(), &token)
        .await
        .unwrap();
    session.mark_established(RemotePort::Data).unwrap();
    assert_eq!(session.phase(), SignalPhase::Established);
    for (socket, addresses) in [control, data].into_iter().zip(&all_addresses) {
        let selected = *addresses.last().unwrap();
        assert_eq!(socket.socket().local_addr().unwrap(), selected);
        assert_eq!(socket.proof().local_address(), selected);
        assert_eq!(socket.proof().candidate().mapped, selected);
        assert_eq!(socket.socket().ttl().unwrap(), expected_ttl);
        assert_released(&addresses[..addresses.len() - 1]).await;
        socket.socket().send(b"handoff").await.unwrap();
        let mut bytes = [0; 8];
        let size =
            tokio::time::timeout(Duration::from_millis(300), socket.socket().recv(&mut bytes))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(&bytes[..size], b"ready");
        socket.close().await.unwrap();
        assert_released(addresses).await;
    }
    for peer in peers {
        peer.await.unwrap();
    }
    let accepts = server
        .captured()
        .into_iter()
        .filter_map(|r| {
            r.body["payload"]
                .as_str()
                .and_then(|p| SessionMessage::parse(p).ok())
        })
        .filter(|m| m.action == Action::Accept)
        .collect::<Vec<_>>();
    assert_eq!(accepts.len(), 2);
    for (accept, addresses) in accepts.iter().zip(&all_addresses) {
        assert_eq!(
            accept.connection.as_ref().unwrap().candidates[0].mapped,
            *addresses.last().unwrap()
        );
    }
    assert_eq!(stun.requests.load(Ordering::SeqCst), 6);
    session.close().await.unwrap();
    server.stop().await;
    stun.stop().await;
}

#[tokio::test]
async fn cancelling_probe_releases_all_251_bound_ports() {
    let _guard = PORT_TESTS.lock().await;
    let stun = NatStun::new(&[40000, 40003, 40009]).await;
    let mut config = stun.config();
    config.force_port_guessing = false;
    let candidates = prepare(ProbeIdentity::random().unwrap(), &config).await;
    assert!(candidates.stats.port_guessing, "随机分配独立触发强化");
    let addresses = candidates.local_addresses().collect::<Vec<_>>();
    assert_eq!(addresses.len(), 251);
    let blackhole = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut remote = local_description();
    remote.candidates = vec![Candidate {
        kind: CandidateKind::Stun,
        address: blackhole.local_addr().unwrap(),
        mapped: "0.0.0.0:0".parse().unwrap(),
    }];
    let token = CancellationToken::default();
    let cancel = token.clone();
    let cancellation = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        cancel.cancel();
    });
    assert!(matches!(
        candidates.punch(&remote, &config, deadline(), &token).await,
        Err(RemoteError::Cancelled)
    ));
    cancellation.await.unwrap();
    assert_released(&addresses).await;
    stun.stop().await;
}
