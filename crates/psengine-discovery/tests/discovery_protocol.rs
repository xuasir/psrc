use psengine_discovery::{
    encode_search_packet, encode_wakeup_packet, parse_ddp_response, send_wakeup, DdpPowerState,
    DiscoveryCancellation, DiscoveryConfig, DiscoveryProtocol, DiscoveryTarget, HostDiscoveryError,
    LanBroadcastHostDiscoveryScanner, WakeupCredential, WakeupRequest,
};
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
struct PacketVectors {
    cases: Vec<PacketCase>,
}

#[derive(Deserialize)]
struct PacketCase {
    name: String,
    protocol: String,
    command: String,
    credential_hex: String,
    hex: String,
}

fn vectors() -> Vec<PacketCase> {
    serde_json::from_str::<PacketVectors>(include_str!("vectors/ddp-packets.json"))
        .unwrap()
        .cases
}

fn expected_packet(name: &str) -> Vec<u8> {
    decode_hex(
        &vectors()
            .into_iter()
            .find(|case| case.name == name)
            .unwrap()
            .hex,
    )
}

fn decode_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn local_socket() -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    socket
}

fn scanner(
    targets: Vec<DiscoveryTarget>,
    timeout: Duration,
    max_packets: usize,
) -> LanBroadcastHostDiscoveryScanner {
    LanBroadcastHostDiscoveryScanner::new(DiscoveryConfig {
        bind_address: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        targets,
        timeout,
        max_packets,
    })
    .unwrap()
}

#[test]
fn encoded_datagrams_match_reference_vectors() {
    for case in vectors() {
        let protocol = match case.protocol.as_str() {
            "ps4" => DiscoveryProtocol::Ps4,
            "ps5" => DiscoveryProtocol::Ps5,
            _ => panic!("unknown vector protocol"),
        };
        let actual = match case.command.as_str() {
            "search" => encode_search_packet(protocol),
            "wake" => encode_wakeup_packet(
                protocol,
                WakeupCredential::from_u64(u64::from_str_radix(&case.credential_hex, 16).unwrap()),
            ),
            _ => panic!("unknown vector command"),
        };
        assert_eq!(actual, decode_hex(&case.hex), "{}", case.name);
    }
}

#[test]
fn registration_credentials_validate_width_and_hide_debug_value() {
    let credential =
        WakeupCredential::from_registration_key(" 31323334614263440000000000000000 ").unwrap();
    assert_eq!(credential, WakeupCredential::from_u64(0x1234abcd));
    assert_eq!(format!("{credential:?}"), "WakeupCredential([redacted])");
    assert_eq!(
        WakeupCredential::from_registration_key("3030303030303031").unwrap(),
        WakeupCredential::from_u64(1)
    );
    for invalid in [
        "",
        "0x",
        "-1",
        "123 xyz",
        "10000000000000000",
        "abcdefg",
        "0000000000000000",
        "ffffffffffffffff",
        "313233343536373839",
    ] {
        assert!(matches!(
            WakeupCredential::from_registration_key(invalid),
            Err(HostDiscoveryError::InvalidCredential)
        ));
    }
}

#[test]
fn response_retains_actual_power_state_and_session_fields() {
    let response = b"HTTP/1.1 620 Server Standby\nHOST-ID: console-5\nhost-name: PS5\nhost-type: PS4\ndevice-discovery-protocol-version:00030010\nhost-request-port:0x3a1\nsystem-version:8050001\nrunning-app-titleid:PPSA21564\nrunning-app-name:Astro Bot\n\0";
    let host = parse_ddp_response(response, IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap();
    assert_eq!(host.power_state, DdpPowerState::Standby);
    assert_eq!(host.platform, app_core::HostPlatform::Ps5);
    assert_eq!(host.host_request_port, Some(929));
    assert_eq!(host.system_version.as_deref(), Some("8050001"));
    assert_eq!(host.running_app_title_id.as_deref(), Some("PPSA21564"));
    let draft = host.to_host_draft("injected-time".to_string());
    assert_eq!(draft.state, app_core::HostConnectionState::Standby);
    assert_eq!(draft.seen_at, "injected-time");
}

#[test]
fn malformed_response_boundaries_are_rejected() {
    for response in [
        b"host-id:a\n".as_slice(),
        b"HTTP/1.1 xyz Error\nhost-id:a\n".as_slice(),
        b"HTTP/1.1 200 OK\nhost-id:a\0b\n".as_slice(),
        b"HTTP/1.1 200 OK\nhost-id:a\nhost-id:b\n".as_slice(),
        b"HTTP/1.1 200 OK\nhost-id:a\nhost-request-port:70000\n".as_slice(),
    ] {
        assert!(matches!(
            parse_ddp_response(response, IpAddr::V4(Ipv4Addr::LOCALHOST)),
            Err(HostDiscoveryError::Parse(_))
        ));
    }
    let oversized = vec![b'x'; psengine_discovery::MAX_DDP_RESPONSE_BYTES + 1];
    assert!(matches!(
        parse_ddp_response(&oversized, IpAddr::V4(Ipv4Addr::LOCALHOST)),
        Err(HostDiscoveryError::Parse(_))
    ));
}

#[test]
fn default_targets_pair_each_console_with_its_protocol_port() {
    let config = DiscoveryConfig::default();
    assert_eq!(
        config.targets,
        vec![
            DiscoveryTarget::new(
                SocketAddr::from((Ipv4Addr::BROADCAST, 987)),
                DiscoveryProtocol::Ps4
            ),
            DiscoveryTarget::new(
                SocketAddr::from((Ipv4Addr::BROADCAST, 9302)),
                DiscoveryProtocol::Ps5
            ),
        ]
    );
}

#[test]
fn invalid_configuration_is_rejected_before_network_use() {
    let mut config = DiscoveryConfig::default();
    config.targets.clear();
    assert!(matches!(
        LanBroadcastHostDiscoveryScanner::new(config),
        Err(HostDiscoveryError::InvalidConfig(_))
    ));
    for (timeout, max_packets) in [
        (Duration::ZERO, 32),
        (Duration::from_secs(61), 32),
        (Duration::from_secs(1), 0),
        (Duration::from_secs(1), 4097),
    ] {
        assert!(matches!(
            LanBroadcastHostDiscoveryScanner::new(DiscoveryConfig {
                timeout,
                max_packets,
                ..DiscoveryConfig::default()
            }),
            Err(HostDiscoveryError::InvalidConfig(_))
        ));
    }
    let config = DiscoveryConfig {
        targets: vec![DiscoveryTarget::new(
            "[::1]:9302".parse().unwrap(),
            DiscoveryProtocol::Ps5,
        )],
        ..DiscoveryConfig::default()
    };
    assert!(matches!(
        LanBroadcastHostDiscoveryScanner::new(config),
        Err(HostDiscoveryError::InvalidConfig(_))
    ));
}

#[test]
fn udp_scan_probes_both_protocols_and_keeps_latest_host_response() {
    let ps4 = local_socket();
    let ps5 = local_socket();
    let targets = vec![
        DiscoveryTarget::new(ps4.local_addr().unwrap(), DiscoveryProtocol::Ps4),
        DiscoveryTarget::new(ps5.local_addr().unwrap(), DiscoveryProtocol::Ps5),
    ];
    let server4 = thread::spawn(move || {
        let mut buffer = [0; 512];
        let (length, source) = ps4.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], expected_packet("ps4-search"));
        for packet in [
            b"invalid\n".as_slice(),
            b"HTTP/1.1 200 OK\nhost-id:a-ps4\ndevice-discovery-protocol-version:00020020\n"
                .as_slice(),
            b"HTTP/1.1 620 Standby\nhost-id:a-ps4\ndevice-discovery-protocol-version:00020020\n"
                .as_slice(),
        ] {
            ps4.send_to(packet, source).unwrap();
        }
    });
    let server5 = thread::spawn(move || {
        let mut buffer = [0; 512];
        let (length, source) = ps5.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], expected_packet("ps5-search"));
        ps5.send_to(
            b"HTTP/1.1 200 OK\nhost-id:b-ps5\ndevice-discovery-protocol-version:00030010\n",
            source,
        )
        .unwrap();
    });
    let hosts = scanner(targets, Duration::from_secs(1), 4)
        .scan_responses(&DiscoveryCancellation::default())
        .unwrap();
    server4.join().unwrap();
    server5.join().unwrap();
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts[0].host_id, "a-ps4");
    assert_eq!(hosts[0].power_state, DdpPowerState::Standby);
    assert_eq!(hosts[1].platform, app_core::HostPlatform::Ps5);
}

#[test]
fn cancellation_during_receive_stops_the_scan() {
    let server = local_socket();
    let target = DiscoveryTarget::new(server.local_addr().unwrap(), DiscoveryProtocol::Ps5);
    let cancellation = DiscoveryCancellation::default();
    let server_cancellation = cancellation.clone();
    let worker = thread::spawn(move || {
        let mut buffer = [0; 512];
        server.recv_from(&mut buffer).unwrap();
        server_cancellation.cancel();
    });
    let start = Instant::now();
    assert!(matches!(
        scanner(vec![target], Duration::from_secs(2), 32).scan_responses(&cancellation),
        Err(HostDiscoveryError::Cancelled)
    ));
    worker.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(matches!(
        scanner(vec![target], Duration::from_secs(1), 32).scan_responses(&cancellation),
        Err(HostDiscoveryError::Cancelled)
    ));
}

#[test]
fn ongoing_datagrams_preserve_the_total_deadline() {
    let server = local_socket();
    let target = DiscoveryTarget::new(server.local_addr().unwrap(), DiscoveryProtocol::Ps4);
    let worker = thread::spawn(move || {
        let mut buffer = [0; 512];
        let (_, source) = server.recv_from(&mut buffer).unwrap();
        for _ in 0..30 {
            server
                .send_to(b"HTTP/1.1 200 OK\nhost-id:a\n", source)
                .unwrap();
            thread::sleep(Duration::from_millis(10));
        }
    });
    let start = Instant::now();
    let hosts = scanner(vec![target], Duration::from_millis(40), 1024)
        .scan_responses(&DiscoveryCancellation::default())
        .unwrap();
    let elapsed = start.elapsed();
    worker.join().unwrap();
    assert_eq!(hosts.len(), 1);
    assert!(elapsed < Duration::from_millis(250), "elapsed: {elapsed:?}");
}

#[test]
fn wakeup_submits_the_complete_reference_datagram() {
    let server = local_socket();
    let target = DiscoveryTarget::new(server.local_addr().unwrap(), DiscoveryProtocol::Ps5);
    let receipt = send_wakeup(&WakeupRequest {
        target,
        credential: WakeupCredential::from_u64(u64::MAX),
    })
    .unwrap();
    let mut buffer = [0; 512];
    let (length, _) = server.recv_from(&mut buffer).unwrap();
    assert_eq!(&buffer[..length], expected_packet("ps5-wake-max"));
    assert_eq!(receipt.bytes_sent, length);
    assert_eq!(receipt.destination, target.address);
}
