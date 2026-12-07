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
        let header = udp.header();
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
fn remote_all_profiles_reuse_ctrl_worker_and_keep_pin_counters_and_actual_switch_ack() {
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
            let switch = peer.udp.data();
            assert_eq!(switch.len(), 24);
            assert_eq!(&switch[..8], &[0, 0, 0, 16, 0, 13, 0, 0]);
            let mut body = peer.udp.local.to_be_bytes().to_vec();
            body.extend(peer.udp.remote.to_be_bytes());
            udp::send(&peer.udp.socket, &[Packet::new(Kind::SwitchAck, body)]);
            released.recv_timeout(Duration::from_secs(2)).unwrap();
            peer.udp.finish();
            finished.send(()).unwrap();
        });
        let mut engine = LanControlSessionEngine::with_remote_socket(
            socket,
            support::config(Duration::from_secs(2)),
            udp::config(),
        )
        .unwrap();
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
            matches!(ready,ControlSessionExecutionResult::ControlReady { context, .. } if context.session_nonce == Some([17;16]) && context.peer_address.unwrap().port() == port)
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
        done.recv_timeout(Duration::from_secs(2)).unwrap();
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
