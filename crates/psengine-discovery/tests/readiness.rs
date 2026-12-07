use psengine_discovery::{
    probe_ready_targets, DiscoveryCancellation, DiscoveryProtocol, DiscoveryTarget,
    HostDiscoveryError,
};
use std::{net::UdpSocket, time::Duration};

#[test]
fn readiness_uses_real_power_responses_for_ipv4_and_ipv6() {
    for address in ["127.0.0.1:0", "[::1]:0"] {
        let socket = UdpSocket::bind(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let target = DiscoveryTarget::new(socket.local_addr().unwrap(), DiscoveryProtocol::Ps5);
        let peer = std::thread::spawn(move || {
            let mut bytes = [0u8; 2048];
            for status in ["620 Server Standby", "200 OK"] {
                let (_, client) = socket.recv_from(&mut bytes).unwrap();
                let response = format!("HTTP/1.1 {status}\nhost-id:aabbccddeeff\nhost-name:PS5\ndevice-discovery-protocol-version:00030010\nhost-request-port:9295\n");
                socket.send_to(response.as_bytes(), client).unwrap();
            }
        });
        let cancellation = DiscoveryCancellation::default();
        assert!(!probe_ready_targets(std::slice::from_ref(&target), &cancellation).unwrap());
        assert!(probe_ready_targets(std::slice::from_ref(&target), &cancellation).unwrap());
        peer.join().unwrap();
    }
}

#[test]
fn cancelled_readiness_stops_before_sending_a_search() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let target = DiscoveryTarget::new(socket.local_addr().unwrap(), DiscoveryProtocol::Ps5);
    let cancellation = DiscoveryCancellation::default();
    cancellation.cancel();
    assert!(matches!(
        probe_ready_targets(&[target], &cancellation),
        Err(HostDiscoveryError::Cancelled)
    ));
    assert_eq!(
        socket.recv_from(&mut [0u8; 128]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
