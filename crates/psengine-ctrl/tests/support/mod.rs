use app_core::{
    HostPlatform, HostRegistrationTarget, RemotePlayProtocolProfile as Profile,
    SessionCredentialMaterial, SessionLaunchRequest,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::{RegistrationCipherFamily as Family, SessionCipher};
use psengine_ctrl::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

pub fn cipher(profile: Profile, nonce: [u8; 16]) -> SessionCipher {
    let family = match profile {
        Profile::Ps4V8 | Profile::Ps4V9 => Family::Ps4Legacy,
        Profile::Ps4V10 => Family::Ps4Modern,
        Profile::Ps5V1 => Family::Ps5,
    };
    SessionCipher::new(family, nonce, std::array::from_fn(|i| i as u8 * 3))
}
pub fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}
pub fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                return stream;
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(error) => panic!("accept: {error}"),
        }
    }
}
pub fn read_header(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let count = stream.read(&mut chunk).unwrap();
        assert!(count > 0);
        bytes.extend_from_slice(&chunk[..count]);
        if bytes.ends_with(b"\r\n\r\n") {
            return String::from_utf8(bytes).unwrap();
        }
        assert!(bytes.len() < 8192);
    }
}
pub fn request(profile: Profile, port: u16) -> ControlSessionStartRequest {
    ControlSessionStartRequest {
        host_name: "Local Console".into(),
        launch_request: SessionLaunchRequest {
            host_id: "console".into(),
            host_address: "127.0.0.1".into(),
            platform: profile.platform(),
            credentials: SessionCredentialMaterial {
                rp_regist_key: "0123456789abcdef".into(),
                rp_key: "000306090c0f1215181b1e2124272a2d".into(),
                rp_key_type: 0,
                server_mac: "aabbccddeeff".into(),
            },
            server_nickname: None,
            ap_ssid: None,
            ap_bssid: None,
            ap_key: None,
            ap_name: None,
            created_at: "2026-12-04T00:00:00Z".into(),
            target: Some(HostRegistrationTarget {
                profile,
                registration_port: 9295,
                session_port: port,
                psn_account_id: None,
            }),
        },
    }
}
pub fn config(timeout: Duration) -> ControlNetworkConfig {
    ControlNetworkConfig {
        connect_timeout: timeout,
        authentication_timeout: timeout,
        idle_timeout: Duration::from_secs(2),
        frame_timeout: timeout,
        write_timeout: timeout,
    }
}
pub fn wait_for(
    engine: &mut dyn ControlSessionEngine,
    matches: impl Fn(&ControlSessionExecutionResult) -> bool,
) -> ControlSessionExecutionResult {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let result = engine
            .execute(ControlSessionCommand::PollControlSignal)
            .unwrap();
        if matches(&result) {
            return result;
        }
        assert!(
            !matches!(result, ControlSessionExecutionResult::Failed { .. }),
            "{result:?}"
        );
        assert!(Instant::now() < deadline, "等待控制事件超时: {result:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}
pub struct Peer {
    pub stream: TcpStream,
    pub cipher: SessionCipher,
    pub send_counter: u64,
    pub receive_counter: u64,
}
impl Peer {
    pub fn handshake(listener: &TcpListener, profile: Profile, nonce: [u8; 16]) -> Self {
        Self::handshake_with_codec(listener, profile, nonce, ControlVideoCodec::H264)
    }
    pub fn handshake_with_codec(
        listener: &TcpListener,
        profile: Profile,
        nonce: [u8; 16],
        codec: ControlVideoCodec,
    ) -> Self {
        let mut session = accept(listener);
        let header = read_header(&mut session);
        let path = if profile == Profile::Ps5V1 {
            "/sie/ps5/rp/sess/init"
        } else if profile == Profile::Ps4V10 {
            "/sie/ps4/rp/sess/init"
        } else {
            "/sce/rp/session"
        };
        assert!(header.starts_with(&format!("GET {path} HTTP/1.1\r\n")));
        assert!(header.contains("RP-Registkey: 0123456789abcdef\r\n"));
        session
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nRP-Nonce: {}\r\n\r\n",
                    STANDARD.encode(nonce)
                )
                .as_bytes(),
            )
            .unwrap();
        drop(session);
        let mut stream = accept(listener);
        let header = read_header(&mut stream);
        let cipher = cipher(profile, nonce);
        assert!(header.starts_with(&format!(
            "GET {} HTTP/1.1\r\n",
            path.replace("/init", "/ctrl")
                + if path == "/sce/rp/session" {
                    "/ctrl"
                } else {
                    ""
                }
        )));
        let fields: Vec<_> = header
            .split("\r\n")
            .filter_map(|line| line.split_once(": "))
            .collect();
        let value = |key: &str| fields.iter().find(|(name, _)| *name == key).unwrap().1;
        assert_eq!(value("RP-Version"), profile.rp_version().unwrap_or("8.0"));
        assert_eq!(
            &*cipher.decrypt(0, &STANDARD.decode(value("RP-Auth")).unwrap()),
            &[1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let device = cipher.decrypt(1, &STANDARD.decode(value("RP-Did")).unwrap());
        assert_eq!(&device[..10], &[0, 0x18, 0, 0, 0, 7, 0, 0x40, 0, 0x80]);
        assert_eq!(&device[26..], &[0; 6]);
        assert_eq!(
            &*cipher.decrypt(2, &STANDARD.decode(value("RP-OSType")).unwrap()),
            b"Win10.0.0\0"
        );
        let mut receive_counter = 3;
        if matches!(profile, Profile::Ps4V10 | Profile::Ps5V1) {
            assert_eq!(
                &*cipher.decrypt(3, &STANDARD.decode(value("RP-StartBitrate")).unwrap()),
                &[0; 4]
            );
            receive_counter += 1;
        }
        if profile == Profile::Ps5V1 {
            assert_eq!(
                &*cipher.decrypt(4, &STANDARD.decode(value("RP-StreamingType")).unwrap()),
                &codec.streaming_type().to_le_bytes()
            );
            receive_counter += 1;
        }
        Self {
            stream,
            cipher,
            send_counter: 0,
            receive_counter,
        }
    }
    pub fn response(&mut self, profile: Profile) -> Vec<u8> {
        let mut server_type = [0; 16];
        server_type[0] = if profile.platform() == HostPlatform::Ps5 {
            2
        } else {
            1
        };
        let encrypted = self.cipher.encrypt(self.send_counter, &server_type);
        self.send_counter += 1;
        format!(
            "HTTP/1.1 200 OK\r\nRP-Server-Type: {}\r\nRP-Prohibit: 1\r\n\r\n",
            STANDARD.encode(encrypted)
        )
        .into_bytes()
    }
    pub fn frame(&mut self, kind: u16, payload: &[u8]) -> Vec<u8> {
        let mut bytes = (payload.len() as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(&kind.to_be_bytes());
        bytes.extend_from_slice(&[0; 2]);
        if !payload.is_empty() {
            bytes.extend(self.cipher.encrypt(self.send_counter, payload));
            self.send_counter += 1;
        }
        bytes
    }
    pub fn read_frame(&mut self) -> (u16, Vec<u8>) {
        let mut head = [0; 8];
        self.stream.read_exact(&mut head).unwrap();
        assert_eq!(&head[6..], &[0, 0]);
        let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        if length > 0 {
            payload = self.cipher.decrypt(self.receive_counter, &payload).to_vec();
            self.receive_counter += 1;
        }
        (u16::from_be_bytes(head[4..6].try_into().unwrap()), payload)
    }
}
