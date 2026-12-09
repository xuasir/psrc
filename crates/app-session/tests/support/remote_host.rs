#![allow(dead_code)]
use crate::{psn, rudp_peer, takion_peer::Host};
use app_core::RemotePlayProtocolProfile as Profile;
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::*;
use psengine_ctrl::{ControlProtocolState, ControlSessionOptions};
use psengine_remote::{
    holepunch::*,
    rudp::wire::{Kind, Packet},
};
use psengine_takion::{protocol::*, wire::*, TakionVersion};
use std::net::{SocketAddr, UdpSocket};
use zeroize::Zeroizing;

pub fn punch(
    socket: UdpSocket,
    identity: ProbeIdentity,
    connected: bool,
) -> (UdpSocket, SocketAddr) {
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let mut bytes = [0; 2048];
    let (n, source) = socket.recv_from(&mut bytes).unwrap();
    let packet = ProbePacket::parse(&bytes[..n]).unwrap();
    let local = packet.sender.clone();
    assert!(packet.matches(&identity, &local));
    socket
        .send_to(&packet.response(source).unwrap().encode(), source)
        .unwrap();
    socket
        .send_to(
            &ProbePacket::request(&identity, &local, [1, 2, 3, 4, 5]).encode(),
            source,
        )
        .unwrap();
    loop {
        let (n, sender) = socket.recv_from(&mut bytes).unwrap();
        assert_eq!(source, sender);
        let packet = ProbePacket::parse(&bytes[..n]).unwrap();
        if packet.kind == ProbeKind::Response {
            break;
        }
    }
    if connected {
        socket.connect(source).unwrap();
    }
    (socket, source)
}
pub fn register(socket: UdpSocket, server: &psn::Mock) -> UdpSocket {
    register_profile(socket, server, Profile::Ps5V1)
}
pub fn family(profile: Profile) -> RegistrationCipherFamily {
    if profile == Profile::Ps5V1 {
        RegistrationCipherFamily::Ps5
    } else {
        RegistrationCipherFamily::Ps4Modern
    }
}
pub fn register_profile(socket: UdpSocket, server: &psn::Mock, profile: Profile) -> UdpSocket {
    register_profile_with_finish(socket, server, profile, true)
}
pub fn register_profile_with_finish(
    socket: UdpSocket,
    server: &psn::Mock,
    profile: Profile,
    finish: bool,
) -> UdpSocket {
    let mut peer = rudp_peer::Peer::handshake(socket, 0xffff, false);
    let header = peer.header();
    assert!(header.starts_with(&format!("POST {} HTTP/1.1", profile.request_path())));
    let length = header
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .unwrap()
        .parse()
        .unwrap();
    let payload = peer.read_bytes(length);
    let captured = server.captured();
    let params: serde_json::Value = if profile == Profile::Ps5V1 {
        let command = captured
            .iter()
            .rev()
            .find(|r| r.path.contains("cloudAssistedNavigation"))
            .unwrap();
        serde_json::from_str(
            command.body["commandDetail"]["parameters"]["initialParams"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    } else {
        captured
            .iter()
            .rev()
            .find(|r| r.path.contains("wakeUp"))
            .unwrap()
            .body["data"]
            .clone()
    };
    let bytes = |name: &str| {
        Zeroizing::new(
            STANDARD
                .decode(params[name].as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap(),
        )
    };
    let secrets = RemoteRegistrationSecrets {
        data1: bytes("data1"),
        data2: bytes("data2"),
        custom: Zeroizing::new(std::array::from_fn(|i| i as u8 * 7)),
    };
    let token = [&payload[0x191..0x199], &payload[0xc7..0xcf]].concat();
    let (zero, bias, platform) = if profile == Profile::Ps5V1 {
        ("831d489d00da224a41611b871e8b9799", 0x2bu8, "PS5")
    } else {
        (
            "883d2b2c4262939669eb65b6a0068090",
            0u8.wrapping_sub(0x29),
            "PS4",
        )
    };
    let mut seed = [0; 16];
    for i in 0..16 {
        let z = u8::from_str_radix(&zero[i * 2..i * 2 + 2], 16).unwrap();
        let offset = bias.wrapping_sub(i as u8);
        seed[i] = (token[i] ^ (z ^ offset)).wrapping_sub(offset);
    }
    let cipher = RegistrationCipher::from_remote_seed(family(profile), seed, &secrets).unwrap();
    let plaintext = cipher.decrypt(0, &payload[480..]);
    assert!(std::str::from_utf8(&plaintext).unwrap().contains(&format!(
        "Np-AccountId: {}",
        STANDARD.encode(psn::ACCOUNT.to_le_bytes())
    )));
    let fields = format!("{platform}-RegistKey: 0123456789abcdef\r\nRP-Key: {}\r\nRP-KeyType: 1\r\n{platform}-Mac: aabbccddeeff\r\n{platform}-Nickname: Remote Console\r\n\r\n", "05".repeat(16));
    let body = cipher.encrypt(0, fields.as_bytes());
    peer.write(
        &[
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes(),
            body,
        ]
        .concat(),
    );
    if finish {
        peer.finish()
    } else {
        peer.socket
    }
}
pub struct ControlPeer {
    pub udp: rudp_peer::Peer,
    cipher: SessionCipher,
    local: u64,
    remote: u64,
}
impl ControlPeer {
    pub fn start(socket: UdpSocket, nonce: [u8; 16]) -> Self {
        Self::start_profile(socket, nonce, Profile::Ps5V1)
    }
    pub fn start_profile(socket: UdpSocket, nonce: [u8; 16], profile: Profile) -> Self {
        Self::start_profile_with_finish(socket, nonce, profile, true)
    }
    pub fn start_profile_with_finish(
        socket: UdpSocket,
        nonce: [u8; 16],
        profile: Profile,
        finish: bool,
    ) -> Self {
        let mut udp = rudp_peer::Peer::handshake(socket, 100, false);
        assert!(udp.header().starts_with("GET /sie/"));
        udp.write(
            format!(
                "HTTP/1.1 200 OK\r\nRP-Nonce: {}\r\nContent-Length: 0\r\n\r\n",
                STANDARD.encode(nonce)
            )
            .as_bytes(),
        );
        let socket = if finish { udp.finish() } else { udp.socket };
        let mut udp = rudp_peer::Peer::handshake(socket, 200, false);
        let header = udp.header();
        let cipher = SessionCipher::new(family(profile), nonce, [5; 16]);
        let auth = header
            .lines()
            .find_map(|line| line.strip_prefix("RP-Auth: "))
            .unwrap();
        assert_eq!(
            &*cipher.decrypt(0, &STANDARD.decode(auth).unwrap()),
            &[1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let mut peer = Self {
            udp,
            cipher,
            local: 0,
            remote: if profile == Profile::Ps5V1 { 6 } else { 4 },
        };
        let mut server_type = [0; 16];
        server_type[0] = 2;
        let encoded = peer.cipher.encrypt(peer.local, &server_type);
        peer.local += 1;
        let mut bytes = format!(
            "HTTP/1.1 200 OK\r\nRP-Server-Type: {}\r\nContent-Length: 0\r\n\r\n",
            STANDARD.encode(encoded)
        )
        .into_bytes();
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        bytes.extend(peer.frame(4, &[]));
        peer.udp.write(&bytes);
        assert_eq!(peer.read(), (0x8004, b"0007".to_vec()));
        let bytes = peer.frame(5, &[0]);
        peer.udp.write(&bytes);
        let state =
            ControlProtocolState::new(profile, ControlSessionOptions::default(), Some(2), false);
        for message in state.initial_messages() {
            assert_eq!(peer.read(), (message.kind, message.payload));
        }
        peer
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
        self.remote += 1;
        (kind, self.cipher.decrypt(counter, &bytes).to_vec())
    }
    pub fn wait_switch(&mut self) {
        let bytes = self.udp.data();
        assert_eq!(&bytes[..8], &[0, 0, 0, 16, 0, 13, 0, 0]);
    }
    pub fn acknowledge_switch(&self) {
        let mut bytes = self.udp.local.to_be_bytes().to_vec();
        bytes.extend(self.udp.remote.to_be_bytes());
        rudp_peer::send(&self.udp.socket, &[Packet::new(Kind::SwitchAck, bytes)]);
    }
}
pub fn probe(socket: UdpSocket) -> UdpSocket {
    let saved = socket.try_clone().unwrap();
    let mut host = Host::accept(socket, false);
    assert_eq!(host.read_message(), Message::ProtocolRequest(vec![9]));
    host.send_message(Message::ProtocolAck(Some(9)));
    assert!(matches!(host.read_message(), Message::Big(_)));
    host.send_message(Message::Bang(Bang {
        version: 9,
        token: 0,
        key_accepted: true,
        version_accepted: true,
        session: String::new(),
        public_key: None,
        signature: None,
        version_text: None,
        extended: None,
    }));
    loop {
        let bytes = host.read_raw();
        if packet_type(&bytes).unwrap() == 3 {
            host.socket.send_to(&bytes, host.peer).unwrap();
            continue;
        }
        host.handle(&bytes);
        while let Some(message) = host.take_message() {
            match message {
                Message::Senkusha(SenkushaCommand::Mtu(m)) => host.send_av(
                    true,
                    m.id as u16,
                    &vec![0; m.requested as usize - 28 - 21],
                    TakionVersion::Probe,
                ),
                Message::Senkusha(SenkushaCommand::ClientMtu(m)) if m.enabled => {
                    host.send_message(Message::Senkusha(SenkushaCommand::ClientMtu(m)))
                }
                Message::Disconnect { .. } => return saved,
                _ => {}
            }
        }
    }
}
pub fn media_ready(socket: UdpSocket, nonce: [u8; 16]) -> Host {
    media_ready_profile(socket, nonce, Profile::Ps5V1)
}
pub fn media_ready_profile(socket: UdpSocket, nonce: [u8; 16], profile: Profile) -> Host {
    let mut h = Host::accept(socket, false);
    let Message::Big(big) = h.read_message() else {
        panic!()
    };
    let cipher = SessionCipher::new(family(profile), nonce, [5; 16]);
    let mut plain = STANDARD.decode(&big.launch_spec).unwrap();
    let zero = cipher.encrypt(0, &vec![0; plain.len()]);
    for (b, k) in plain.iter_mut().zip(zero) {
        *b ^= k;
    }
    plain.pop();
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    let key: [u8; 16] = STANDARD
        .decode(json["handshakeKey"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let mut private = [0; 32];
    private[31] = 2;
    let exchange = MediaKeyExchange::from_private_key(&private).unwrap();
    let offer = exchange.offer(&key);
    let secret = exchange
        .derive_shared(
            big.public_key.as_ref().unwrap(),
            big.signature.as_ref().unwrap(),
            &key,
            PeerKeyAuthentication::VerifyHmac,
        )
        .unwrap();
    h.send_message(Message::Bang(Bang {
        version: big.version,
        token: 7,
        key_accepted: true,
        version_accepted: true,
        session: "host-session".into(),
        public_key: Some(offer.public_key.to_vec()),
        signature: Some(offer.authentication.to_vec()),
        version_text: None,
        extended: None,
    }));
    h.security
        .install(
            MediaCipher::new(MediaDirection::HostToClient, &key, &secret),
            MediaCipher::new(MediaDirection::ClientToHost, &key, &secret),
        )
        .unwrap();
    let mut info = StreamInfo::input_audio();
    info.resolutions = vec![Resolution {
        width: 1920,
        height: 1080,
        video_header: vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96],
    }];
    info.congestion_interval = Some(50);
    h.send_message(Message::StreamInfo(info));
    assert_eq!(h.read_message(), Message::StreamInfoAck);
    assert!(matches!(h.read_message(), Message::Controller(_)));
    assert!(matches!(h.read_message(), Message::StreamInfo(_)));
    assert_eq!(h.read_message(), Message::IdrRequest);
    h
}
