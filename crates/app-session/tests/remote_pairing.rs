#[path = "../../psengine-remote/tests/psn_support/mod.rs"]
mod psn;
#[path = "support/remote_host.rs"]
mod remote_host;
#[path = "support/remote_mapping.rs"]
mod remote_mapping;
#[path = "../../psengine-remote/tests/support/mod.rs"]
mod rudp_peer;
#[path = "../../psengine-takion/tests/support/mod.rs"]
mod takion_peer;
use app_core::{CancellationToken, RemotePlayProtocolProfile};
use app_session::remote::*;
use psengine_remote::{holepunch::*, signaling::*};
use std::{
    net::UdpSocket,
    sync::{Arc, Mutex},
    time::Duration,
};

// 同一真实 HTTP/WebSocket/UDP 对端分别验证成功与注册前取消。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_only_registers_and_releases_resources_or_cancels_before_commit() {
    for cancel in [false, true] {
        let server = Arc::new(psn::Mock::new(psn::Mode::Normal, false).await);
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let identity = ProbeIdentity::random().unwrap();
        let mut description = psn::local_description();
        description.sid = identity.sid;
        description.hashed_id = identity.hashed_id.clone();
        description.candidates = vec![Candidate {
            kind: CandidateKind::Local,
            address: socket.local_addr().unwrap(),
            mapped: "0.0.0.0:0".parse().unwrap(),
        }];
        server.set_udp(vec![description]);
        let host_server = server.clone();
        let host = std::thread::spawn(move || {
            let (socket, source) = remote_host::punch(socket, identity, true);
            if !cancel {
                let _ = remote_host::register(socket, &host_server);
            }
            source
        });
        let mapping = Arc::new(remote_mapping::Mapping::default());
        let config = RemoteNetworkConfig {
            signal: psn::config(),
            holepunch: HolePunchConfig {
                stun: stun::StunConfig {
                    discovery_url: None,
                    servers: vec![],
                    ..Default::default()
                },
                retry_interval: Duration::from_millis(20),
                ..Default::default()
            },
            rudp: rudp_peer::config(),
            mapping: Some(mapping.clone()),
            addresses: vec!["127.0.0.1".parse().unwrap()],
            prepare_timeout: Duration::from_secs(8),
            registration_timeout: Duration::from_secs(3),
            ..Default::default()
        };
        let connector = RemoteConnector::new(
            tokio::runtime::Handle::current(),
            server.client.clone(),
            config,
        )
        .unwrap();
        let token = CancellationToken::default();
        let stages = Mutex::new(Vec::new());
        let result = connector
            .pair_only(
                RemoteTarget {
                    host_id: "pair-only-console".into(),
                    profile: RemotePlayProtocolProfile::Ps5V1,
                    device: Some([0x11; 32]),
                },
                &token,
                &|stage| {
                    stages.lock().unwrap().push(stage);
                    if stage == RemotePairingStage::Connecting {
                        assert!(!mapping.added.lock().unwrap().is_empty());
                    }
                    if cancel && stage == RemotePairingStage::Registering {
                        token.cancel();
                    }
                },
            )
            .await;
        if cancel {
            assert_eq!(result, Err(RemotePairingError::Cancelled));
        } else {
            let artifact = result.unwrap();
            assert_eq!(&*artifact.rp_key, &"05".repeat(16));
            assert_eq!(artifact.server_mac, "aabbccddeeff");
        }
        assert_eq!(
            *stages.lock().unwrap(),
            vec![
                RemotePairingStage::Opening,
                RemotePairingStage::Connecting,
                RemotePairingStage::Registering,
                RemotePairingStage::Cleaning
            ]
        );
        let source = host.join().unwrap();
        UdpSocket::bind(source).unwrap();
        assert_eq!(
            *mapping.added.lock().unwrap(),
            *mapping.deleted.lock().unwrap()
        );
        assert!(server.client.pending_creations().is_empty());
        assert!(server
            .captured()
            .iter()
            .any(|request| request.method == "DELETE"));
        let server = Arc::try_unwrap(server).ok().unwrap();
        server.stop().await;
    }
}
