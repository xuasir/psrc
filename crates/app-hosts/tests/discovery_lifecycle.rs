use app_core::*;
use app_hosts::{HostRepository, InMemoryHostRepository};
use psengine_discovery::*;
use std::{
    net::UdpSocket,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

struct TestClock(Mutex<String>);
impl Clock for TestClock {
    fn now_rfc3339(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

fn status(running: bool) -> HostDiscoveryStatus {
    HostDiscoveryStatus {
        running,
        last_scan_at: None,
        generation: 0,
    }
}

#[test]
fn local_udp_stop_restart_rejects_old_results_and_confirms_wakeup() {
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let target = DiscoveryTarget::new(server.local_addr().unwrap(), DiscoveryProtocol::Ps5);
    let peer = std::thread::spawn(move || {
        let mut buf = [0; 1024];
        for (expected, code) in [("SRCH", Some(620)), ("WAKEUP", None), ("SRCH", Some(200))] {
            let (length, source) = server.recv_from(&mut buf).unwrap();
            assert!(buf[..length].starts_with(expected.as_bytes()));
            if let Some(code) = code {
                let response = format!("HTTP/1.1 {code} Status\n host-id:aabbccddeeff\nhost-name:Console\ndevice-discovery-protocol-version:00030010\nhost-request-port:9295\nsystem-version:8050001\nrunning-app-titleid:DEMO\nrunning-app-name:Game\n\0");
                server.send_to(response.as_bytes(), source).unwrap();
            }
        }
    });
    let scanner = Arc::new(
        LanBroadcastHostDiscoveryScanner::new(DiscoveryConfig {
            bind_address: "127.0.0.1:0".parse().unwrap(),
            targets: vec![target],
            timeout: Duration::from_millis(200),
            max_packets: 1,
        })
        .unwrap(),
    );
    let repo = InMemoryHostRepository::empty();
    repo.update_discovery_status(status(true)).unwrap();
    let generation = repo.get_discovery_status().generation;
    let (tx, rx) = mpsc::channel();
    let mut worker = spawn_discovery_poller(
        scanner.clone(),
        generation,
        Duration::from_secs(10),
        system_clock(),
        move |snapshot| {
            tx.send(snapshot.unwrap()).unwrap();
        },
    );
    let old = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.request_stop();
    worker.join().unwrap();
    assert!(repo
        .apply_discovery_snapshot(old.generation, old.hosts.clone(), old.scanned_at.clone())
        .unwrap());
    assert_eq!(
        repo.get_host_by_id("aabbccddeeff").unwrap().state,
        HostConnectionState::Standby
    );
    repo.update_discovery_status(status(false)).unwrap();
    assert!(!repo
        .apply_discovery_snapshot(old.generation, old.hosts.clone(), old.scanned_at.clone())
        .unwrap());
    send_wakeup(&WakeupRequest {
        target,
        credential: WakeupCredential::from_u64(1),
    })
    .unwrap();
    repo.update_discovery_status(status(true)).unwrap();
    let generation = repo.get_discovery_status().generation;
    assert!(!repo
        .apply_discovery_snapshot(old.generation, old.hosts, old.scanned_at)
        .unwrap());
    let (tx, rx) = mpsc::channel();
    let mut worker = spawn_discovery_poller(
        scanner,
        generation,
        Duration::from_secs(10),
        system_clock(),
        move |snapshot| {
            tx.send(snapshot.unwrap()).unwrap();
        },
    );
    let current = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.request_stop();
    worker.join().unwrap();
    assert!(repo
        .apply_discovery_snapshot(current.generation, current.hosts, current.scanned_at)
        .unwrap());
    let host = repo.get_host_by_id("aabbccddeeff").unwrap();
    assert_eq!(host.state, HostConnectionState::Ready);
    let data = &host.discovery.unwrap().protocol_data;
    assert_eq!(data.host_request_port, Some(9295));
    assert_eq!(data.system_version.as_deref(), Some("8050001"));
    assert_eq!(data.running_app_title_id.as_deref(), Some("DEMO"));
    assert_eq!(data.running_app_name.as_deref(), Some("Game"));
    peer.join().unwrap();
}

#[test]
fn manual_identity_survives_discovery_and_only_expired_observations_go_offline() {
    let clock = Arc::new(TestClock(Mutex::new("2026-12-04T01:00:00Z".into())));
    let repo = InMemoryHostRepository::empty_with_clock(clock.clone());
    let manual = repo
        .upsert_manual_host(ManualHostDraft {
            id: None,
            name: "我的名称".into(),
            address: "192.168.1.2".into(),
            platform: HostPlatform::Ps5,
            labels: vec![],
            note: None,
        })
        .unwrap();
    let observation = parse_ddp_response(b"HTTP/1.1 200 OK\nhost-id:aabbccddeeff\nhost-name:Console\ndevice-discovery-protocol-version:00030010\nsystem-version:8050001\n\0", "192.168.1.2".parse().unwrap()).unwrap().to_host_draft(clock.now_rfc3339());
    repo.upsert_discovered_hosts(vec![observation.clone()])
        .unwrap();
    assert_eq!(repo.list_hosts().len(), 1);
    let host = repo.get_host_by_id(&manual.id).unwrap();
    assert_eq!(host.name, "我的名称");
    assert_eq!(
        host.discovery.unwrap().protocol_data.host_id.as_deref(),
        Some("aabbccddeeff")
    );
    *clock.0.lock().unwrap() = "2026-12-04T01:00:14Z".into();
    repo.upsert_discovered_hosts(vec![]).unwrap();
    assert_eq!(
        repo.get_host_by_id(&manual.id)
            .unwrap()
            .discovery
            .unwrap()
            .discovered_state,
        HostConnectionState::Ready
    );
    *clock.0.lock().unwrap() = "2026-12-04T01:00:16Z".into();
    repo.upsert_discovered_hosts(vec![]).unwrap();
    assert_eq!(
        repo.get_host_by_id(&manual.id)
            .unwrap()
            .discovery
            .unwrap()
            .discovered_state,
        HostConnectionState::Offline
    );
    let mut moved = observation;
    moved.address = "192.168.1.3".into();
    moved.seen_at = clock.now_rfc3339();
    repo.upsert_discovered_hosts(vec![moved]).unwrap();
    assert_eq!(repo.list_hosts().len(), 1);
    assert_eq!(repo.get_host_by_id(&manual.id).unwrap().name, "我的名称");
}

#[test]
fn ipv6_discovery_preserves_source_scope() {
    let host = parse_ddp_response_from(
        b"HTTP/1.1 200 OK\nhost-id:console\n\0",
        "[fe80::1%3]:9302".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        host.to_host_draft("2026-12-04T00:00:00Z".into()).address,
        "fe80::1%3"
    );
}
