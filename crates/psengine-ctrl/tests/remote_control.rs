#[allow(dead_code)]
mod support;
#[path = "../../psengine-remote/tests/support/mod.rs"]
mod udp;
use app_core::RemotePlayProtocolProfile as Profile;
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::SessionCipher;
use psengine_ctrl::*;
use psengine_remote::rudp::wire::{Kind, Packet};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

struct Peer {
    udp: udp::Peer,
    cipher: SessionCipher,
    local: u64,
    remote: u64,
}
impl Peer {
    fn handshake(socket: std::net::UdpSocket, profile: Profile, nonce: [u8; 16]) -> Self {
        let original = socket.peer_addr().unwrap();
        let mut udp = udp::Peer::handshake(socket, 100, false);
        let header = udp.header();
        assert!(header.contains(&format!("Host: {}\r\n", udp.socket.local_addr().unwrap())));
        assert!(header.contains("RP-Registkey: 0123456789abcdef\r\n"));
        udp.write(
            format!(
                "HTTP/1.1 200 OK\r\nRP-Nonce: {}\r\nContent-Length: 3\r\n\r\npad",
                STANDARD.encode(nonce)
            )
            .as_bytes(),
        );
        let socket = udp.finish();
        let mut udp = udp::Peer::handshake(socket, 200, false);
        assert_eq!(udp.socket.peer_addr().unwrap(), original);
        // 小于本回环 MTU 的 ctrl 请求只用 HTTP 响应证明送达。
        let header = String::from_utf8(udp.data_without_ack()).unwrap();
        assert!(header.ends_with("\r\n\r\n"));
        assert!(header.contains(&format!("Host: {}\r\n", udp.socket.local_addr().unwrap())));
        let cipher = support::cipher(profile, nonce);
        let auth = header
            .lines()
            .find_map(|line| line.strip_prefix("RP-Auth: "))
            .unwrap();
        assert_eq!(
            &*cipher.decrypt(0, &STANDARD.decode(auth).unwrap()),
            &[1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        Self {
            udp,
            cipher,
            local: 0,
            remote: match profile {
                Profile::Ps5V1 => 6,
                Profile::Ps4V10 => 4,
                _ => 3,
            },
        }
    }
    fn frame(&mut self, kind: u16, payload: &[u8]) -> Vec<u8> {
        let mut bytes = (payload.len() as u32).to_be_bytes().to_vec();
        bytes.extend(kind.to_be_bytes());
        bytes.extend([0, 0]);
        if !payload.is_empty() {
            bytes.extend(self.cipher.encrypt(self.local, payload));
            self.local += 1;
        }
        bytes
    }
    fn response(&mut self) -> Vec<u8> {
        let mut server_type = [0; 16];
        server_type[0] = 2;
        let encrypted = self.cipher.encrypt(self.local, &server_type);
        self.local += 1;
        format!(
            "HTTP/1.1 200 OK\r\nRP-Server-Type: {}\r\nContent-Length: 0\r\n\r\n",
            STANDARD.encode(encrypted)
        )
        .into_bytes()
    }
    fn read(&mut self) -> (u16, Vec<u8>) {
        let (kind, bytes) = self.udp.frame();
        if bytes.is_empty() {
            return (kind, bytes);
        }
        let counter = if kind == 0x8004 {
            self.remote - 1
        } else {
            self.remote
        };
        let payload = self.cipher.decrypt(counter, &bytes).to_vec();
        self.remote += 1;
        (kind, payload)
    }
}
#[test]
fn control_http_response_retires_request_and_short_segment_preserves_next_heartbeat() {
    let (socket, host) = udp::sockets();
    let port = host.local_addr().unwrap().port();
    let mut config = udp::config();
    config.resend = Duration::from_millis(50);
    config.retries = 1;
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(host, Profile::Ps5V1, [17; 16]);
        let mut response = peer.response();
        response.extend(peer.frame(4, &[]));
        peer.udp.write(&response);
        // 等待 PIN 的时间跨过 GET 的整个重传预算，期间没有任何投递 ACK。
        std::thread::sleep(Duration::from_millis(150));
        let mut body = peer.udp.local.to_be_bytes().to_vec();
        body.extend(peer.udp.remote.to_be_bytes());
        body.extend([0, 0]);
        body.extend(peer.frame(0xfe, &[]));
        peer.udp.local = peer.udp.local.wrapping_add(1);
        // 首段 0x2430 缺少 ACK 边界，次段带完整控制心跳。
        let mut datagram = vec![0xc0, 10, 0x24, 0x4f, 0x24, 0x4f, 0x24, 0x30, 0, 0];
        datagram.extend(
            psengine_remote::rudp::wire::encode(&[Packet::new(Kind::Other(0x262f), body)]).unwrap(),
        );
        peer.udp.socket.send(&datagram).unwrap();
        assert_eq!(peer.read(), (0x1fe, vec![]));
    });
    let mut engine = LanControlSessionEngine::with_remote_socket(
        socket,
        support::config(Duration::from_secs(2)),
        config,
    )
    .unwrap();
    engine
        .execute(ControlSessionCommand::Start(support::request(
            Profile::Ps5V1,
            port,
        )))
        .unwrap();
    support::wait_for(&mut engine, |event| {
        matches!(
            event,
            ControlSessionExecutionResult::AwaitingLoginPin { .. }
        )
    });
    peer.join().unwrap();
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
}
#[test]
fn remote_profiles_require_control_switch_and_keep_exchanging_heartbeats() {
    for profile in [
        Profile::Ps4V8,
        Profile::Ps4V9,
        Profile::Ps4V10,
        Profile::Ps5V1,
    ] {
        let (socket, peer_socket) = udp::sockets();
        let port = peer_socket.local_addr().unwrap().port();
        let (release, released) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(peer_socket, profile, [17; 16]);
            let mut bytes = peer.response();
            bytes.extend(peer.frame(0x34, b"early"));
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            bytes.extend(peer.frame(4, &[]));
            peer.udp.write(&bytes);
            assert_eq!(peer.read(), (0x8004, b"9999".to_vec()));
            let bytes = peer.frame(5, &[1]);
            peer.udp.write(&bytes);
            assert_eq!(peer.read(), (0x8004, b"0007".to_vec()));
            let bytes = peer.frame(5, &[0]);
            peer.udp.write(&bytes);
            let state = ControlProtocolState::new(
                profile,
                ControlSessionOptions::default(),
                Some(2),
                false,
            );
            for message in state.initial_messages() {
                assert_eq!(peer.read(), (message.kind, message.payload));
            }
            // 一个完整64KiB控制payload跨UDP分片，密码计数只消费一次。
            let mut bytes = peer.frame(0x1111, &vec![9; 65536]);
            bytes.extend(peer.frame(0xfe, &[]));
            bytes.extend(peer.frame(0x21, &[0; 32]));
            peer.udp.write(&bytes);
            assert_eq!(peer.read(), (0x1fe, vec![]));
            let (kind, payload) = peer.read();
            assert_eq!(kind, 0x23);
            assert_eq!(payload.len(), 65536);
            assert!(payload[36..].iter().all(|b| *b == b'a'));
            let switch = peer.udp.data_without_ack();
            assert_eq!(switch.len(), 24);
            assert_eq!(&switch[..8], &[0, 0, 0, 16, 0, 13, 0, 0]);
            // 只交付 0x0034，扩展前缀中的两个字节不能退休切换请求。
            let mut body = peer.udp.local.to_be_bytes().to_vec();
            body.extend([0xab, 0xcd]);
            body.extend(peer.frame(0x34, b"switch"));
            peer.udp.local = peer.udp.local.wrapping_add(1);
            udp::send(&peer.udp.socket, &[Packet::new(Kind::Other(0x482f), body)]);
            peer.udp.wait_ack(peer.udp.local);
            let duplicate = peer.frame(0x34, b"duplicate");
            peer.udp.write(&duplicate);
            released.recv_timeout(Duration::from_secs(2)).unwrap();
            if profile == Profile::Ps5V1 {
                peer.udp
                    .socket
                    .set_read_timeout(Some(Duration::from_secs(6)))
                    .unwrap();
                // 不再下发心跳请求，等客户端按时补发。只用 0x242e 回应保活。
                assert_eq!(peer.udp.data_without_ack(), [0, 0, 0, 0, 1, 0xfe, 0, 0]);
                let mut ack = peer.udp.local.to_be_bytes().to_vec();
                ack.extend(peer.udp.remote.to_be_bytes());
                udp::send(&peer.udp.socket, &[Packet::new(Kind::SwitchAck, ack)]);
                std::thread::sleep(Duration::from_millis(1100));
                let request = peer.frame(0xfe, &[]);
                peer.udp.write(&request);
                assert_eq!(peer.read(), (0x1fe, vec![]));
            }
            peer.udp.finish();
            finished.send(()).unwrap();
        });
        let mut network = support::config(Duration::from_secs(2));
        network.idle_timeout = Duration::from_millis(5500);
        let mut engine =
            LanControlSessionEngine::with_remote_socket(socket, network, udp::config()).unwrap();
        engine
            .execute(ControlSessionCommand::Start(support::request(
                profile, port,
            )))
            .unwrap();
        support::wait_for(&mut engine, |e| {
            matches!(
                e,
                ControlSessionExecutionResult::AwaitingLoginPin {
                    pin_incorrect: false,
                    ..
                }
            )
        });
        engine
            .execute(ControlSessionCommand::SubmitLoginPin { pin: "9999".into() })
            .unwrap();
        support::wait_for(&mut engine, |e| {
            matches!(
                e,
                ControlSessionExecutionResult::AwaitingLoginPin {
                    pin_incorrect: true,
                    ..
                }
            )
        });
        engine
            .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
            .unwrap();
        let ready = support::wait_for(&mut engine, |e| {
            matches!(e, ControlSessionExecutionResult::ControlReady { .. })
        });
        assert!(
            matches!(ready,ControlSessionExecutionResult::ControlReady { context, .. } if !context.stream_switch_acknowledged && context.session_nonce == Some([17;16]) && context.peer_address.unwrap().port() == port)
        );
        support::wait_for(&mut engine, |e| {
            matches!(
                e,
                ControlSessionExecutionResult::ProtocolEvent {
                    event: ControlEvent::KeyboardOpened { .. },
                    ..
                }
            )
        });
        engine
            .execute(ControlSessionCommand::SendControl(
                ControlCommand::SetKeyboardText("a".repeat(CONTROL_KEYBOARD_MAX_TEXT)),
            ))
            .unwrap();
        support::wait_for(&mut engine, |e| {
            matches!(
                e,
                ControlSessionExecutionResult::ProtocolEvent {
                    event: ControlEvent::KeyboardTextSubmitted { .. },
                    ..
                }
            )
        });
        engine.request_remote_switch().unwrap();
        support::wait_for(
            &mut engine,
            |e| matches!(e,ControlSessionExecutionResult::ProtocolEvent { event: ControlEvent::StreamSwitchAcknowledged, context, .. } if context.stream_switch_acknowledged),
        );
        release.send(()).unwrap();
        assert!(engine.request_remote_switch().is_err());
        done.recv_timeout(Duration::from_secs(8)).unwrap();
        support::wait_for(&mut engine, |e| {
            matches!(e, ControlSessionExecutionResult::Interrupted { .. })
        });
        assert!(engine.control_context().is_none());
        engine.execute(ControlSessionCommand::Disconnect).unwrap();
        peer.join().unwrap();
    }
}
struct Factory(Mutex<Vec<std::net::UdpSocket>>);
impl RemoteControlSocketFactory for Factory {
    fn prepare(
        &self,
        _: &app_core::SessionLaunchRequest,
        _: Instant,
        token: &app_core::CancellationToken,
    ) -> Result<std::net::UdpSocket, ControlProtocolError> {
        if token.is_cancelled() {
            return Err(ControlProtocolError::Cancelled);
        }
        self.0
            .lock()
            .unwrap()
            .pop()
            .ok_or(ControlProtocolError::Unavailable)
    }
}
#[test]
fn remote_recovery_prepares_new_socket_nonce_and_counters() {
    let mut sockets = Vec::new();
    let mut peers = Vec::new();
    let (release, released) = mpsc::channel();
    let released = Arc::new(Mutex::new(released));
    for generation in 0..2 {
        let (socket, peer_socket) = udp::sockets();
        sockets.push(socket);
        let released = released.clone();
        peers.push(std::thread::spawn(move || {
            let mut peer = Peer::handshake(peer_socket, Profile::Ps5V1, [generation; 16]);
            let mut bytes = peer.response();
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            peer.udp.write(&bytes);
            let state = ControlProtocolState::new(
                Profile::Ps5V1,
                ControlSessionOptions::default(),
                Some(2),
                false,
            );
            for message in state.initial_messages() {
                assert_eq!(peer.read(), (message.kind, message.payload));
            }
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
            peer.udp.finish();
        }));
    }
    sockets.reverse();
    let mut engine = LanControlSessionEngine::with_remote_factory(
        Arc::new(Factory(Mutex::new(sockets))),
        support::config(Duration::from_secs(2)),
        udp::config(),
    )
    .unwrap();
    // HTTP Host和控制上下文使用工厂提供的实际对端。
    engine
        .execute(ControlSessionCommand::Start(support::request(
            Profile::Ps5V1,
            9295,
        )))
        .unwrap();
    for generation in 0..2 {
        let ready = support::wait_for(&mut engine, |e| {
            matches!(e, ControlSessionExecutionResult::ControlReady { .. })
        });
        assert!(
            matches!(ready,ControlSessionExecutionResult::ControlReady { context, .. } if context.session_nonce == Some([generation;16]))
        );
        release.send(()).unwrap();
        support::wait_for(&mut engine, |e| {
            matches!(e, ControlSessionExecutionResult::Interrupted { .. })
        });
        if generation == 0 {
            engine.execute(ControlSessionCommand::Resume).unwrap();
        }
    }
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    for peer in peers {
        peer.join().unwrap();
    }
}
