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
    register_profile_with_finish(socket, server, profile, true).0
}
pub fn register_profile_with_finish(
    socket: UdpSocket,
    server: &psn::Mock,
    profile: Profile,
    finish: bool,
) -> (UdpSocket, (u32, u16)) {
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
    let response = [
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes(),
        body,
    ]
    .concat();
    // 注册响应带 SESSION 前缀，凭据和后续控制连接仍须沿原端口交接。
    rudp_peer::send(
        &peer.socket,
        &Packet::session(peer.local, peer.remote, &response).unwrap(),
    );
    peer.wait_ack(peer.local.wrapping_add(1));
    let expected = (peer.header_id, peer.remote);
    (if finish { peer.finish() } else { peer.socket }, expected)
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
        Self::start_profile_with_finish(socket, nonce, profile, true, None, None)
    }
    pub fn start_profile_with_finish(
        socket: UdpSocket,
        nonce: [u8; 16],
        profile: Profile,
        finish: bool,
        registered: Option<(u32, u16)>,
        wait_for_data: Option<std::sync::mpsc::Receiver<()>>,
    ) -> Self {
        let mut udp = rudp_peer::Peer::handshake(socket, 100, false);
        if let Some(expected) = registered {
            assert_eq!((udp.header_id, udp.init_sequence), expected);
        }
        assert!(udp.header().starts_with("GET /sie/"));
        udp.write(
            format!(
                "HTTP/1.1 200 OK\r\nRP-Nonce: {}\r\nContent-Length: 0\r\n\r\n",
                STANDARD.encode(nonce)
            )
            .as_bytes(),
        );
        let expected = (udp.header_id, udp.remote);
        let socket = if finish { udp.finish() } else { udp.socket };
        let mut udp = rudp_peer::Peer::handshake(socket, 200, false);
        assert_eq!((udp.header_id, udp.init_sequence), expected);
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
        if wait_for_data.is_none() {
            bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        }
        bytes.extend(peer.frame(4, &[]));
        peer.udp.write(&bytes);
        assert_eq!(peer.read(), (0x8004, b"0007".to_vec()));
        let bytes = peer.frame(5, &[0]);
        peer.udp.write(&bytes);
        if let Some(punched) = wait_for_data {
            punched
                .recv_timeout(std::time::Duration::from_secs(16))
                .unwrap();
            let identity = peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX");
            peer.udp.write(&identity);
        }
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
    pub fn acknowledge_switch_delivery(&self) {
        let mut bytes = self.udp.local.to_be_bytes().to_vec();
        bytes.extend(self.udp.remote.to_be_bytes());
        rudp_peer::send(&self.udp.socket, &[Packet::new(Kind::SwitchAck, bytes)]);
    }
    pub fn confirm_switch(&mut self) {
        let bytes = self.frame(0x34, &[]);
        self.udp.write(&bytes);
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
pub fn h264_sample() -> (&'static [u8], &'static [u8]) {
    let sample = include_bytes!("../../../../iosapp/PSRCTests/Fixtures/h264.h264");
    // 该单帧样本依次含 SPS、PPS、SEI、IDR。前两个 NAL 随 StreamInfo 发送。
    let picture = sample
        .windows(4)
        .position(|nal| nal == [0, 0, 1, 6])
        .unwrap();
    sample.split_at(picture)
}
pub fn send_picture(host: &mut Host, frame: u16, picture: &[u8]) {
    // 回环探测 MTU 为 576，留出 IP、UDP 和 Takion 头。
    let chunks = picture.chunks(500);
    let total = chunks.len() as u16;
    for (index, chunk) in chunks.enumerate() {
        let mut payload = ((500 - chunk.len()) as u16).to_be_bytes().to_vec();
        payload.extend_from_slice(chunk);
        host.send_video_unit(index as u16, frame, index as u16, total, 0, &payload);
    }
}
pub fn exchange_after_picture(host: &mut Host, profile: Profile) {
    let version = if profile == Profile::Ps5V1 {
        TakionVersion::Ps5
    } else {
        TakionVersion::Ps4
    };
    let mut pressed = false;
    let mut released = false;
    let mut microphone = false;
    while !(pressed && released && microphone) {
        let bytes = host.read_raw();
        match packet_type(&bytes).unwrap() {
            0 => host.handle(&bytes),
            1 => {
                let p = host.security.open(&bytes, Some(12..bytes.len())).unwrap();
                host.security.commit(&p);
                match u16::from_be_bytes([bytes[1], bytes[2]]) {
                    0 => {
                        assert_eq!(bytes[3], 0);
                        assert_eq!(&p.bytes[12..], &[0x80, 0x88, 255]);
                        pressed = true;
                    }
                    1 => {
                        assert_eq!(bytes[3], 1);
                        assert_eq!(&p.bytes[12..], &[0x80, 0x88, 0, 0x80, 0x88, 255]);
                        released = true;
                    }
                    n => panic!("意外输入序号 {n}"),
                }
            }
            3 => {
                let header = AvHeader::parse(version, &bytes).unwrap();
                assert_eq!((header.packet_index, header.frame_index), (0, 1));
                assert_eq!(
                    (
                        header.audio_unit_size,
                        header.audio_source_count,
                        header.audio_fec_count
                    ),
                    (40, 1, 2)
                );
                let p = host
                    .security
                    .open(&bytes, Some(header.payload_offset..bytes.len()))
                    .unwrap();
                host.security.commit(&p);
                assert_eq!(&p.bytes[header.payload_offset..], &[0x5a; 120]);
                microphone = true;
            }
            5 | 6 => {}
            ty => panic!("意外媒体包 {ty}"),
        }
    }
    host.send_av(false, 42, &[8, 9, 10], version);
    host.send_data(1, 7, &[0, 80, 160]);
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
        width: 128,
        height: 72,
        video_header: h264_sample().0.to_vec(),
    }];
    info.congestion_interval = Some(50);
    h.send_message(Message::StreamInfo(info));
    assert_eq!(h.read_message(), Message::StreamInfoAck);
    assert!(matches!(h.read_message(), Message::Controller(_)));
    assert!(matches!(h.read_message(), Message::StreamInfo(_)));
    assert_eq!(h.read_message(), Message::IdrRequest);
    h
}
