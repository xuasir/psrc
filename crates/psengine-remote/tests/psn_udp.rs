mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use psengine_remote::{holepunch::*, signaling::*};
use psn_support::*;
use std::{sync::Arc, time::Duration};
use tokio::net::UdpSocket;
fn config_udp() -> HolePunchConfig {
    HolePunchConfig {
        stun: stun::StunConfig {
            discovery_url: None,
            servers: vec![],
            ..Default::default()
        },
        retry_interval: Duration::from_millis(20),
        ..Default::default()
    }
}
#[tokio::test]
async fn psn_two_rounds_use_probe_proof_and_preserve_early_data_offer() {
    two_rounds(false).await;
}
#[tokio::test]
async fn psn_two_rounds_reply_to_host_probes_after_accept() {
    two_rounds(true).await;
}
async fn two_rounds(confirm_after_accept: bool) {
    let server = Arc::new(Mock::new(Mode::Normal, false).await);
    let stun = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let stun_address = stun.local_addr().unwrap();
    let stun_task = tokio::spawn(async move {
        let mut bytes = [0; 64];
        loop {
            let (_, client) = stun.recv_from(&mut bytes).await.unwrap();
            let mut response = vec![1, 1, 0, 12];
            response.extend_from_slice(&bytes[4..20]);
            response.extend_from_slice(&[0, 1, 0, 8, 0, 1]);
            response.extend_from_slice(&client.port().to_be_bytes());
            response.extend_from_slice(&[127, 0, 0, 1]);
            stun.send_to(&response, client).await.unwrap();
        }
    });
    let mut udp_config = config_udp();
    udp_config.reverse_timeout = Duration::from_millis(80);
    udp_config.stun.servers = vec![stun::StunServer {
        host: stun_address.ip().to_string(),
        port: stun_address.port(),
    }];

    let identity = ProbeIdentity::random().unwrap();
    let mut descriptions = Vec::new();
    let mut peers = Vec::new();
    for round in 0..2 {
        let host = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut description = local_description();
        description.sid = 22;
        description.hashed_id = ProbeIdentity::random().unwrap().hashed_id;
        description.candidates = vec![Candidate {
            kind: CandidateKind::Stun,
            address: host.local_addr().unwrap(),
            mapped: "0.0.0.0:0".parse().unwrap(),
        }];
        let remote_identity = ProbeIdentity {
            sid: 22,
            hashed_id: description.hashed_id.clone(),
        };
        let local_identity = identity.clone();
        let server = server.clone();
        descriptions.push(description);
        peers.push(tokio::spawn(async move {
            let mut bytes = [0; 2048];
            let (size, source) = host.recv_from(&mut bytes).await.unwrap();
            let packet = ProbePacket::parse(&bytes[..size]).unwrap();
            assert!(packet.matches(&remote_identity, &local_identity));
            host.send_to(&packet.response(source).unwrap().encode(), source)
                .await
                .unwrap();
            host.send_to(
                &ProbePacket::request(&remote_identity, &local_identity, [1, 2, 3, 4, 5]).encode(),
                source,
            )
            .await
            .unwrap();
            loop {
                let (size, _) = host.recv_from(&mut bytes).await.unwrap();
                let packet = ProbePacket::parse(&bytes[..size]).unwrap();
                if packet.kind == ProbeKind::Response {
                    break;
                }
            }
            if !confirm_after_accept {
                return source;
            }
            let accept_ack = if round == 0 { 101 } else { 103 };
            let end = deadline();
            loop {
                let acknowledged = server.captured().iter().any(|request| {
                    request.body["payload"]
                        .as_str()
                        .and_then(|p| SessionMessage::parse(p).ok())
                        .is_some_and(|m| m.action == Action::Result && m.request_id == accept_ack)
                });
                if acknowledged {
                    break;
                }
                assert!(std::time::Instant::now() < end);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            // example 在 ACCEPT 完成后继续发探测；主机拿到回应才交接注册/媒体。
            let followup = ProbePacket::request(&remote_identity, &local_identity, [5, 4, 3, 2, 1]);
            let mut forged = followup.encode();
            forged[4] ^= 1;
            host.send_to(&forged, source).await.unwrap();
            host.send_to(&followup.encode(), source).await.unwrap();
            loop {
                let (size, sender) =
                    tokio::time::timeout(Duration::from_millis(200), host.recv_from(&mut bytes))
                        .await
                        .expect("ACCEPT 后主机请求应得到回应")
                        .unwrap();
                assert_eq!(sender, source);
                let packet = ProbePacket::parse(&bytes[..size]).unwrap();
                if packet.kind == ProbeKind::Response && packet.request == followup.request {
                    assert!(packet.matches(&remote_identity, &local_identity));
                    break;
                }
            }
            source
        }));
    }
    server.set_udp(descriptions);
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    session.start(deadline(), &token).await.unwrap();
    let control = session
        .establish_udp(
            RemotePort::Control,
            identity.clone(),
            vec!["127.0.0.1".parse().unwrap()],
            udp_config.clone(),
            None,
            deadline(),
            &token,
        )
        .await
        .unwrap();
    let data = if confirm_after_accept {
        session
            .establish_udp(
                RemotePort::Data,
                identity,
                vec!["127.0.0.1".parse().unwrap()],
                udp_config.clone(),
                None,
                deadline(),
                &token,
            )
            .await
            .unwrap()
    } else {
        let prepared = PreparedCandidates::prepare(
            identity,
            vec!["127.0.0.1".parse().unwrap()],
            &udp_config,
            None,
            deadline(),
            &token,
        )
        .await
        .unwrap();
        let remote = session
            .offer(RemotePort::Data, prepared.description(), deadline(), &token)
            .await
            .unwrap();
        assert!(matches!(
            session
                .accept_verified(RemotePort::Data, control.proof(), deadline(), &token)
                .await,
            Err(psengine_remote::RemoteError::Identity)
        ));
        let data = prepared
            .punch(&remote, &udp_config, deadline(), &token)
            .await
            .unwrap();
        session
            .accept_verified(RemotePort::Data, data.proof(), deadline(), &token)
            .await
            .unwrap();
        session.mark_established(RemotePort::Data).unwrap();
        data
    };
    let sockets = vec![control, data];
    assert_eq!(session.phase(), SignalPhase::Established);
    assert_ne!(
        sockets[0].socket().local_addr().unwrap(),
        sockets[1].socket().local_addr().unwrap()
    );
    for (peer, socket) in peers.into_iter().zip(&sockets) {
        assert_eq!(peer.await.unwrap(), socket.socket().local_addr().unwrap());
    }
    let captured = server.captured();
    let accepts = captured
        .iter()
        .filter_map(|r| r.body["payload"].as_str())
        .filter_map(|p| SessionMessage::parse(p).ok())
        .filter(|m| m.action == Action::Accept)
        .collect::<Vec<_>>();
    assert_eq!(accepts.len(), 2);
    for (accept, socket) in accepts.iter().zip(&sockets) {
        assert_eq!(
            accept.connection.as_ref().unwrap().candidates[0],
            *socket.proof().candidate()
        );
        if confirm_after_accept {
            assert_eq!(socket.stats.discarded, 1);
        }
    }
    session.close().await.unwrap();
    for socket in sockets {
        socket.close().await.unwrap();
    }
    assert_eq!(server.deleted(), 1);
    Arc::try_unwrap(server).ok().unwrap().stop().await;
    stun_task.abort();
    let _ = stun_task.await;
}
