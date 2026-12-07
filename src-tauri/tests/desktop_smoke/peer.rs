#[allow(dead_code)]
#[path = "../../../crates/psengine-ctrl/tests/support/mod.rs"]
mod control_peer;
#[path = "../../../crates/psengine-takion/tests/support/media.rs"]
mod media_peer;

use app_core::RemotePlayProtocolProfile as Profile;
use psengine_crypto::{RegistrationCipherFamily, SessionCipher};
use psengine_ctrl::{ControlProtocolState, ControlSessionOptions};
use psengine_takion::{protocol::*, wire::*, TakionVersion};
use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, UdpSocket},
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const VIDEO: &[u8] = include_bytes!("../../../iosapp/PSRCTests/Fixtures/h264.h264");
pub struct Console {
    pub control_port: u16,
    pub clients: mpsc::Receiver<SocketAddr>,
    pub released: mpsc::Receiver<usize>,
    tasks: Vec<JoinHandle<()>>,
}
impl Console {
    pub fn start() -> Self {
        let listener = control_peer::listener();
        let control_port = listener.local_addr().unwrap().port();
        let probe_socket = UdpSocket::bind("127.0.0.1:9297").expect("隔离本地 Senkusha 对端端口");
        let media_socket = UdpSocket::bind("127.0.0.1:9296").expect("隔离本地 Takion 对端端口");
        let discovery_socket = UdpSocket::bind("127.0.0.1:9302").expect("隔离本地 DDP 对端端口");
        let (clients, client_receiver) = mpsc::channel();
        let (control_ended, ended_receiver) = mpsc::channel();
        let (released, release_receiver) = mpsc::channel();
        let tasks = vec![
            std::thread::spawn(move || control(listener, control_ended)),
            std::thread::spawn(move || probe(probe_socket)),
            std::thread::spawn(move || media(media_socket, clients, ended_receiver, released)),
            std::thread::spawn(move || {
                discovery_socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                for _ in 0..2 {
                    let mut bytes = [0; 2048];
                    let (size, client) = discovery_socket.recv_from(&mut bytes).unwrap();
                    assert!(bytes[..size].starts_with(b"SRCH * HTTP/1.1\n"));
                    discovery_socket.send_to(b"HTTP/1.1 200 OK\nhost-id:aabbccddeeff\nhost-request-port:997\ndevice-discovery-protocol-version:00030010\n", client).unwrap();
                }
            }),
        ];
        Self {
            control_port,
            clients: client_receiver,
            released: release_receiver,
            tasks,
        }
    }
    pub fn join(self) {
        for task in self.tasks {
            task.join().expect("本地协议对端正常退出");
        }
    }
}

fn control(listener: TcpListener, ended: mpsc::Sender<usize>) {
    for attempt in 0..2 {
        let mut peer = control_peer::Peer::handshake(&listener, Profile::Ps5V1, [4 + attempt; 16]);
        peer.stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let response = String::from_utf8(peer.response(Profile::Ps5V1))
            .unwrap()
            .replace("RP-Prohibit: 1", "RP-Prohibit: 0");
        let mut bytes = response.into_bytes();
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        peer.stream.write_all(&bytes).unwrap();
        let options = ControlSessionOptions {
            keyboard: true,
            dualsense: true,
            session_id_fallback: true,
            ..Default::default()
        };
        for message in
            ControlProtocolState::new(Profile::Ps5V1, options, Some(2), false).initial_messages()
        {
            assert_eq!(peer.read_frame(), (message.kind, message.payload));
        }
        loop {
            let mut head = [0; 8];
            match peer.stream.read_exact(&mut head) {
                Ok(()) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
                    ) =>
                {
                    break
                }
                Err(error) => panic!("控制退出：{error}"),
            }
            let mut body = vec![0; u32::from_be_bytes(head[..4].try_into().unwrap()) as usize];
            peer.stream.read_exact(&mut body).unwrap();
            if !body.is_empty() {
                let _ = peer.cipher.decrypt(peer.receive_counter, &body);
                peer.receive_counter += 1;
            }
        }
        ended.send(attempt as usize).unwrap();
    }
}

fn probe(mut socket: UdpSocket) {
    for _ in 0..2 {
        // Tauri 原生初始化完成后再进入两秒协议握手窗口。
        wait_media_init(&socket);
        let mut host = crate::support::Host::accept(socket, false);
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
        'session: loop {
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
                    Message::Disconnect { .. } => break 'session,
                    _ => {}
                }
            }
        }
        socket = host.socket;
    }
}

fn send_video(host: &mut crate::support::Host, frame: u16) {
    let size = VIDEO.len().div_ceil(2);
    let sources: Vec<_> = VIDEO
        .chunks(size)
        .map(|chunk| {
            let mut shard = ((size - chunk.len()) as u16).to_be_bytes().to_vec();
            shard.extend(chunk);
            shard.resize(size + 2, 0);
            shard
        })
        .collect();
    let parity = psengine_stream::fec::encode(&sources, 1).unwrap();
    // 只送一个 source 和 parity，完整画面必须经正式 FEC 恢复再交付原生硬解。
    media_peer::send_video_frame(host, frame * 2, frame, 2, &parity[0]);
    media_peer::send_video_frame(host, frame * 2 + 1, frame, 0, &sources[0]);
}

fn wait_media_init(socket: &UdpSocket) {
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut bytes = [0; 65536];
    while Instant::now() < deadline {
        match socket.peek_from(&mut bytes) {
            Ok((n, _))
                if ControlPacket::parse(&bytes[..n])
                    .is_ok_and(|packet| packet.chunk == Chunk::Init) =>
            {
                return
            }
            Ok(_) => {
                socket.recv_from(&mut bytes).unwrap();
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(error) => panic!("新的媒体连接：{error}"),
        }
    }
    panic!("新的媒体连接超时");
}

fn media(
    mut socket: UdpSocket,
    clients: mpsc::Sender<SocketAddr>,
    control_ended: mpsc::Receiver<usize>,
    released: mpsc::Sender<usize>,
) {
    for attempt in 0..2 {
        wait_media_init(&socket);
        let cipher = SessionCipher::new(
            RegistrationCipherFamily::Ps5,
            [4 + attempt; 16],
            std::array::from_fn(|i| i as u8 * 3),
        );
        let mut host = media_peer::encrypted_host_with_cipher(socket, cipher);
        let mut info = StreamInfo::input_audio();
        info.resolutions = vec![Resolution {
            width: 128,
            height: 72,
            video_header: VIDEO.to_vec(),
        }];
        info.audio_channels = vec![AudioChannel {
            kind: 0,
            header: info.audio_header.clone(),
            raw_pcm: Some(true),
        }];
        info.congestion_interval = Some(50);
        host.send_message(Message::StreamInfo(info));
        assert_eq!(host.read_message(), Message::StreamInfoAck);
        assert!(matches!(host.read_message(), Message::Controller(c) if c.kind == Some(6)));
        assert!(matches!(host.read_message(), Message::StreamInfo(_)));
        assert_eq!(host.read_message(), Message::IdrRequest);
        clients.send(host.peer).unwrap();
        send_video(&mut host, 7);
        for frame in 1..=40 {
            host.send_av(
                false,
                frame,
                &16384i16.to_le_bytes().repeat(120),
                TakionVersion::Ps5,
            );
        }
        host.socket
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut next_frame = Instant::now() + Duration::from_millis(33);
        let (mut video_frame, mut audio_frame) = (8, 41);
        while Instant::now() < deadline {
            if control_ended
                .try_recv()
                .is_ok_and(|ended| ended == attempt as usize)
            {
                break;
            }
            // 按实际串流持续供帧，覆盖 AppKit 窗口/Metal 表面启动期间的帧淘汰。
            if Instant::now() >= next_frame {
                send_video(&mut host, video_frame);
                video_frame += 1;
                for _ in 0..12 {
                    host.send_av(
                        false,
                        audio_frame,
                        &16384i16.to_le_bytes().repeat(120),
                        TakionVersion::Ps5,
                    );
                    audio_frame += 1;
                }
                next_frame = Instant::now() + Duration::from_millis(33);
            }
            let mut bytes = [0; 65536];
            match host.socket.peek_from(&mut bytes) {
                Ok((n, source))
                    if source != host.peer
                        || ControlPacket::parse(&bytes[..n])
                            .is_ok_and(|packet| packet.chunk == Chunk::Init) =>
                {
                    assert_eq!(
                        control_ended.recv_timeout(Duration::from_secs(1)).unwrap(),
                        attempt as usize
                    );
                    break;
                }
                Ok(_) => {}
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue
                }
                Err(error) => panic!("媒体退出：{error}"),
            }
            let bytes = host.read_raw();
            if packet_type(&bytes).unwrap() == 0 {
                host.handle(&bytes);
            }
            while host.take_message().is_some() {}
        }
        assert!(Instant::now() < deadline, "对端等待桌面退出超时");
        released.send(attempt as usize).unwrap();
        socket = host.socket;
    }
}
