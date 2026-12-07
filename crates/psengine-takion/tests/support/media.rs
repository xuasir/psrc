#![allow(dead_code)]
use crate::support::Host;
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::*;
use psengine_takion::{launch::*, protocol::*, TakionVersion};
use std::{net::UdpSocket, time::Duration};
pub fn options() -> LaunchOptions {
    LaunchOptions {
        version: TakionVersion::Ps5,
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_kbps: 15000,
        mtu_in: 1454,
        mtu_out: 1454,
        rtt: Duration::from_millis(1),
        codec: VideoCodec::H264,
        dualsense: true,
    }
}
pub fn host_ready(socket: UdpSocket) -> Host {
    host_ready_with_header(socket, vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96])
}
pub fn encrypted_host(socket: UdpSocket) -> Host {
    encrypted_host_with_cipher(
        socket,
        SessionCipher::new(RegistrationCipherFamily::Ps5, [4; 16], [5; 16]),
    )
}
pub fn encrypted_host_with_cipher(socket: UdpSocket, cipher: SessionCipher) -> Host {
    let mut h = Host::accept(socket, false);
    let Message::Big(big) = h.read_message() else {
        panic!()
    };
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
        version: 12,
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
    h
}
pub fn host_ready_with_header(socket: UdpSocket, video_header: Vec<u8>) -> Host {
    let mut h = encrypted_host(socket);
    let mut info = StreamInfo::input_audio();
    info.resolutions = vec![Resolution {
        width: 1920,
        height: 1080,
        video_header,
    }];
    info.congestion_interval = Some(50);
    h.send_message(Message::StreamInfo(info));
    assert_eq!(h.read_message(), Message::StreamInfoAck);
    assert!(matches!(h.read_message(), Message::Controller(_)));
    assert!(matches!(h.read_message(), Message::StreamInfo(_)));
    assert_eq!(h.read_message(), Message::IdrRequest);
    h
}
pub fn send_video(h: &mut Host, index: u16, unit: u16, payload: &[u8]) {
    send_video_frame(h, index, 7, unit, payload);
}
pub fn send_video_frame(h: &mut Host, index: u16, frame: u16, unit: u16, payload: &[u8]) {
    let pos = h.security.reserve(payload.len() + 16).unwrap();
    let mut b = vec![0; 21];
    b[0] = 2;
    b[1..3].copy_from_slice(&index.to_be_bytes());
    b[3..5].copy_from_slice(&frame.to_be_bytes());
    b[5..9].copy_from_slice(&(((unit as u32) << 21) | (2 << 10) | 1).to_be_bytes());
    b[9] = 1;
    b[14..18].copy_from_slice(&(pos as u32).to_be_bytes());
    b.extend(payload);
    let end = b.len();
    h.security.seal(&mut b, pos, Some(21..end)).unwrap();
    h.socket.send_to(&b, h.peer).unwrap();
}
