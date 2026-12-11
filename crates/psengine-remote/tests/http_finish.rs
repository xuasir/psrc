mod support;
use app_core::CancellationToken;
use psengine_remote::{
    rudp::{
        wire::{self, Kind, Packet},
        Config, Connection, HandshakeSeed, RudpStream,
    },
    RemoteError,
};
use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};
use support::*;

#[test]
fn complete_http_response_accepts_companion_segments_before_and_during_finish() {
    let (socket, host) = sockets();
    let original = socket.local_addr().unwrap();
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(host, 30, false);
        assert_eq!(peer.data(), b"request");
        send(
            &peer.socket,
            &Packet::session(peer.local, peer.remote, response).unwrap(),
        );
        let next = peer.local.wrapping_add(1);
        peer.wait_ack(next);
        // 第二次 ACK 来自 finish_http，确保另一个伴随段在收尾期间到达。
        peer.wait_ack(next);
        send(
            &peer.socket,
            &[
                Packet::new(
                    Kind::Other(0x2400),
                    [next.to_be_bytes(), peer.remote.to_be_bytes()].concat(),
                ),
                Packet::new(Kind::Finish, vec![]),
            ],
        );
        peer.socket
    });
    let token = CancellationToken::default();
    let mut stream = open(socket, &token);
    stream.write_all(b"request").unwrap();
    let mut bytes = vec![0; response.len()];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes[..], response);
    stream.finish_http(deadline()).unwrap();
    assert_eq!(
        stream.into_socket().unwrap().local_addr().unwrap(),
        original
    );
    let _host = peer.join().unwrap();
}

fn open(socket: std::net::UdpSocket, token: &CancellationToken) -> RudpStream {
    open_with_config(socket, token, config())
}

fn open_with_config(
    socket: std::net::UdpSocket,
    token: &CancellationToken,
    config: Config,
) -> RudpStream {
    let mut connection = Connection::new(socket, config).unwrap();
    connection
        .handshake(HandshakeSeed::random().unwrap(), deadline(), token)
        .unwrap();
    RudpStream::new(connection, token.clone()).unwrap()
}

#[test]
fn ambiguous_http_segments_report_only_metadata_and_release_the_port() {
    for (flags, kind) in [
        (0xc, Kind::Other(0x362f)),
        (3, Kind::Data),
        (0xc, Kind::Session),
    ] {
        let (socket, host) = sockets();
        let original = socket.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(host, 30, false);
            assert_eq!(peer.data(), b"request");
            peer.write(b"ok");
            peer.wait_ack(peer.local);
            send(
                &peer.socket,
                &[
                    Packet {
                        flags,
                        kind,
                        body: b"private".to_vec(),
                    },
                    Packet::new(Kind::Finish, vec![]),
                ],
            );
            peer.socket
        });
        let mut stream = open(socket, &CancellationToken::default());
        stream.write_all(b"request").unwrap();
        let mut bytes = [0; 2];
        stream.read_exact(&mut bytes).unwrap();
        let error = stream.finish_http(deadline()).unwrap_err();
        assert!(matches!(error, RemoteError::HttpUnexpectedSegment {
            kind: number, flags: actual_flags, body_len: 7,
        } if number == kind.number() && actual_flags == flags));
        assert!(!error.to_string().contains("private"));
        assert!(std::net::UdpSocket::bind(original).is_ok());
        let _host = peer.join().unwrap();
    }
}

#[test]
fn completed_response_retires_unacknowledged_request_before_finish_wait() {
    let (socket, host) = sockets();
    let original = socket.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(host, 30, false);
        // 手动消费请求，故意遗漏请求 ACK；响应仍按正常序号完整发送。
        let packets = receive(&peer.socket).1;
        let request = packets
            .iter()
            .find(|packet| packet.data().is_some())
            .unwrap();
        assert_eq!(request.data().unwrap(), b"request");
        peer.remote = request.sequence().unwrap().wrapping_add(1);
        peer.write(b"response");
        peer.socket
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut acknowledgments = 0;
        let mut bytes = [0; 65536];
        while acknowledgments < 3 {
            match peer.socket.recv(&mut bytes) {
                Ok(n) => {
                    let packets = wire::parse(&bytes[..n]).unwrap();
                    assert!(packets.iter().all(|packet| packet.kind == Kind::Ack));
                    for packet in packets {
                        assert_eq!(packet.sequence(), Some(peer.remote));
                        assert_eq!(packet.acknowledgment(), Some(peer.local));
                        acknowledgments += 1;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break
                }
                Err(error) => panic!("{error}"),
            }
        }
        acknowledgments
    });
    let token = CancellationToken::default();
    let mut stream = open_with_config(
        socket,
        &token,
        Config {
            handshake_wait: Duration::from_millis(60),
            resend: Duration::from_millis(100),
            retries: 0,
            ..config()
        },
    );
    stream.set_timeouts(Duration::from_secs(1), Duration::from_secs(1));
    stream.write_all(b"request").unwrap();
    let mut bytes = [0; 8];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"response");
    let result = stream.finish_http(deadline());
    let acknowledgments = peer.join().unwrap();
    result.unwrap();
    assert_eq!(acknowledgments, 3);
    assert_eq!(stream.stats().retransmitted, 0);
    assert_eq!(
        stream.into_socket().unwrap().local_addr().unwrap(),
        original
    );
}

#[test]
fn missing_finish_retries_ack_then_rehandshakes_on_original_port() {
    let (socket, host) = sockets();
    let original = socket.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(host, 30, false);
        assert_eq!(peer.data(), b"request");
        peer.write(b"response");
        // 同时丢弃接收自动 ACK 和 FINISH 阶段 ACK，模拟主机遗漏 FINISH。
        let mut acknowledgments = 0;
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            assert!(Instant::now() < until);
            let packets = receive(&peer.socket).1;
            if packets.iter().any(|p| p.kind == Kind::Init) {
                assert!(acknowledgments >= 3);
                // 首个 INIT 已消费，要求客户端重发后用同一对端完成握手。
                return Peer::handshake(peer.socket, 60, false)
                    .socket
                    .peer_addr()
                    .unwrap();
            }
            acknowledgments += packets.iter().filter(|p| p.kind == Kind::Ack).count();
        }
    });
    let token = CancellationToken::default();
    let mut stream = open(socket, &token);
    stream.write_all(b"request").unwrap();
    let mut bytes = [0; 8];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"response");
    stream.finish_http(deadline()).unwrap();
    let socket = stream.into_socket().unwrap();
    assert_eq!(socket.local_addr().unwrap(), original);
    let mut connection = Connection::new(socket, config()).unwrap();
    connection
        .handshake(HandshakeSeed::random().unwrap(), deadline(), &token)
        .unwrap();
    assert_eq!(peer.join().unwrap(), original);
}

#[test]
fn finish_fallback_preserves_cancel_deadline_and_unread_data_failures() {
    for mode in 0..4 {
        let (socket, host) = sockets();
        let original = socket.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(host, 30, false);
            assert_eq!(peer.data(), b"request");
            peer.write(b"response");
            if mode == 3 {
                // 完整响应后仍有乱序缺口时，HTTP 回退继续拒绝移交。
                send(
                    &peer.socket,
                    &[psengine_remote::rudp::wire::Packet::data_packet(
                        peer.local.wrapping_add(1),
                        b"gap",
                    )
                    .unwrap()],
                );
            }
            peer
        });
        let token = CancellationToken::default();
        let mut stream = open(socket, &token);
        stream.write_all(b"request").unwrap();
        let mut bytes = [0; 8];
        let count = if mode == 2 { 4 } else { 8 };
        stream.read_exact(&mut bytes[..count]).unwrap();
        let peer = peer.join().unwrap();
        let end = if mode == 1 {
            Instant::now() + Duration::from_millis(5)
        } else {
            deadline()
        };
        if mode == 0 {
            token.cancel();
        }
        let result = stream.finish_http(end);
        match mode {
            0 => assert!(matches!(result, Err(RemoteError::Cancelled))),
            1 => assert!(matches!(result, Err(RemoteError::Timeout(_)))),
            2 => assert!(matches!(result, Err(RemoteError::Invalid(_)))),
            _ => assert!(matches!(result, Err(RemoteError::Phase(_)))),
        }
        assert!(std::net::UdpSocket::bind(original).is_ok());
        drop(peer);
    }
}
