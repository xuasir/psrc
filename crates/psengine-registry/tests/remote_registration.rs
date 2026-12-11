#[path = "../../psengine-remote/tests/support/mod.rs"]
mod udp;
use app_core::CancellationToken;
use psengine_crypto::*;
use psengine_registry::{remote::*, *};
use psengine_remote::{rudp::Connection, signaling::RemoteRegistrationData};
use std::{sync::mpsc, time::Duration};
use zeroize::Zeroizing;
fn data() -> RemoteRegistrationData {
    RemoteRegistrationData {
        data1: Zeroizing::new([1; 16]),
        data2: Zeroizing::new([2; 16]),
        custom: Zeroizing::new([3; 16]),
    }
}
fn cipher(profile: RegistrationProtocolProfile, payload: &[u8]) -> RegistrationCipher {
    let (family, bias, zero) = if profile == RegistrationProtocolProfile::Ps5V1 {
        (
            RegistrationCipherFamily::Ps5,
            0x2bu8,
            "831d489d00da224a41611b871e8b9799",
        )
    } else {
        (
            RegistrationCipherFamily::Ps4Modern,
            0u8.wrapping_sub(0x29),
            "883d2b2c4262939669eb65b6a0068090",
        )
    };
    let token = [&payload[0x191..0x199], &payload[0xc7..0xcf]].concat();
    let mut seed = [0; 16];
    for i in 0..16 {
        let z = u8::from_str_radix(&zero[i * 2..i * 2 + 2], 16).unwrap();
        let offset = bias.wrapping_sub(i as u8);
        seed[i] = (token[i] ^ (z ^ offset)).wrapping_sub(offset);
    }
    let data = data();
    RegistrationCipher::from_remote_seed(
        family,
        seed,
        &RemoteRegistrationSecrets {
            data1: data.data1,
            data2: data.data2,
            custom: data.custom,
        },
    )
    .unwrap()
}
fn request(profile: RegistrationProtocolProfile) -> RemoteRegistrationRequest {
    RemoteRegistrationRequest {
        host_id: "remote-console".into(),
        profile,
        account_id: AccountId::parse("AQIDBAUGBwg=").unwrap(),
        data: data(),
    }
}
#[test]
fn ps4_ps5_auto_register_encrypted_response_then_rehandshake_same_socket() {
    for profile in [
        RegistrationProtocolProfile::Ps4V10,
        RegistrationProtocolProfile::Ps5V1,
    ] {
        let (client, host) = udp::sockets();
        let original = client.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut peer = udp::Peer::handshake(host, 0xffff, false);
            let bytes = peer.data();
            let boundary = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let header = std::str::from_utf8(&bytes[..boundary]).unwrap();
            assert!(header.starts_with(&format!("POST {} HTTP/1.1", profile.request_path())));
            assert!(header.contains("HOST: 127.0.0.1\r\n"));
            let length: usize = header
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .unwrap()
                .parse()
                .unwrap();
            let payload = &bytes[boundary..];
            assert_eq!(payload.len(), length);
            let cipher = cipher(profile, payload);
            let plaintext = cipher.decrypt(0, &payload[480..]);
            assert!(std::str::from_utf8(&plaintext)
                .unwrap()
                .contains("Np-AccountId: AQIDBAUGBwg="));
            let platform = if profile == RegistrationProtocolProfile::Ps5V1 {
                "PS5"
            } else {
                "PS4"
            };
            let fields=format!("{platform}-RegistKey: 0123456789abcdef\r\nRP-Key: {}\r\nRP-KeyType: 1\r\n{platform}-Mac: aabbccddeeff\r\n{platform}-Nickname: Remote Console\r\n\r\n","11".repeat(16));
            let body = cipher.encrypt(0, fields.as_bytes());
            let response =
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
            peer.write(&[response, body].concat());
            let expected = (peer.header_id, peer.remote);
            let socket = peer.finish();
            let peer = udp::Peer::handshake(socket, 25, false);
            assert_eq!((peer.header_id, peer.init_sequence), expected);
            tx.send(peer.socket.peer_addr().unwrap()).unwrap();
        });
        let result = register(
            client,
            request(profile),
            udp::config(),
            udp::deadline(),
            &CancellationToken::default(),
        )
        .unwrap();
        assert_eq!(result.socket.local_addr().unwrap(), original);
        assert_eq!(result.artifact.rp_key, "11".repeat(16));
        assert_eq!(result.artifact.target.as_ref().unwrap().profile, profile);
        let mut connection = Connection::new(result.socket, udp::config()).unwrap();
        connection
            .handshake(
                result.next_handshake,
                udp::deadline(),
                &CancellationToken::default(),
            )
            .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), original);
        connection.close();
        thread.join().unwrap();
    }
}
#[test]
fn registration_rejection_cancel_and_bad_body_release_port() {
    for mode in 0..3 {
        let (client, host) = udp::sockets();
        let original = client.local_addr().unwrap();
        let token = CancellationToken::default();
        let cancel = token.clone();
        let thread = std::thread::spawn(move || {
            let mut peer = udp::Peer::handshake(host, 100, false);
            let header = peer.header();
            let length = header
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .unwrap()
                .parse()
                .unwrap();
            let payload = peer.read_bytes(length);
            if mode == 0 {
                peer.write(b"HTTP/1.1 403 Denied\r\nRP-Application-Reason: 80108b09\r\nContent-Length: 0\r\n\r\n");
            } else if mode == 1 {
                cancel.cancel();
            } else {
                let body = cipher(RegistrationProtocolProfile::Ps5V1, &payload)
                    .encrypt(0, b"RP-Key: bad\r\n\r\n");
                peer.write(
                    &[
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len())
                            .into_bytes(),
                        body,
                    ]
                    .concat(),
                );
                peer.finish();
            }
        });
        let result = register(
            client,
            request(RegistrationProtocolProfile::Ps5V1),
            udp::config(),
            udp::deadline(),
            &token,
        );
        match mode {
            0 => assert!(matches!(
                result,
                Err(RegistrationProtocolError::TransportRejected {
                    status_code: 403,
                    ..
                })
            )),
            1 => assert!(matches!(result, Err(RegistrationProtocolError::Cancelled))),
            _ => assert!(matches!(
                result,
                Err(RegistrationProtocolError::InvalidInput(_))
            )),
        };
        thread.join().unwrap();
        assert!(std::net::UdpSocket::bind(original).is_ok());
    }
}
