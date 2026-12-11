mod support;
use app_core::CancellationToken;
use psengine_remote::{
    rudp::{
        wire::{Kind, Packet},
        Connection, Event, HandshakeSeed, RudpStream,
    },
    RemoteError,
};
use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};
use support::*;
fn open(
    socket: std::net::UdpSocket,
    config: psengine_remote::rudp::Config,
) -> (Connection, CancellationToken) {
    let token = CancellationToken::default();
    let mut client = Connection::new(socket, config).unwrap();
    client
        .handshake(
            HandshakeSeed {
                sequence: 0xfffd,
                header: 0x01020304,
            },
            deadline(),
            &token,
        )
        .unwrap();
    (client, token)
}
#[test]
fn handshake_retries_advance_sequence_and_data_retransmits_before_cumulative_ack() {
    let (client, socket) = sockets();
    let peer = std::thread::spawn(move || {
        let peer = Peer::handshake(socket, 0xfffe, true);
        let (original, packets) = receive(&peer.socket);
        assert_eq!(packets[0].kind, Kind::Session);
        assert_eq!(packets[1].sequence(), Some(1));
        send(&peer.socket, &[Packet::ack(0xfffe, 3)]); // 未来ACK保持原包在途。
        assert_eq!(receive(&peer.socket).0, original);
        send(&peer.socket, &[Packet::ack(0xfffe, 2)]);
        for (sequence, bytes) in [
            (0, b"c".as_slice()),
            (0xffff, b"b"),
            (0xfffe, b"a"),
            (0xfffe, b"a"),
        ] {
            send(
                &peer.socket,
                &[Packet::data_packet(sequence, bytes).unwrap()],
            );
        }
        send(
            &peer.socket,
            &[Packet {
                flags: 3,
                kind: Kind::Other(0xeeee),
                body: vec![8],
            }],
        );
        peer
    });
    let (mut client, token) = open(client, config());
    client
        .send_session(b"GET /test HTTP/1.1\r\n\r\n", deadline(), &token)
        .unwrap();
    let mut bytes = Vec::new();
    let mut unknown = false;
    while bytes.len() < 3 || !unknown {
        match client.poll(deadline(), &token).unwrap().unwrap() {
            Event::Data { bytes: data, .. } => bytes.extend(data),
            Event::Unknown(packet) => {
                assert_eq!(packet.flags, 3);
                unknown = true;
            }
            _ => {}
        }
    }
    assert_eq!(bytes, b"abc");
    assert_eq!(client.counters(), (2, Some(1)));
    assert_eq!(client.pending_packets(), 0);
    assert_eq!(client.stats().retransmitted, 1);
    assert_eq!(client.stats().duplicate, 1);
    assert!(client.stats().rejected >= 1);
    let _peer = peer.join().unwrap();
}
#[test]
fn actual_switch_ack_is_distinct_from_ordinary_ack_and_unsolicited_switch() {
    let (client, socket) = sockets();
    let peer = std::thread::spawn(move || {
        let peer = Peer::handshake(socket, 9, false);
        let (_, packets) = receive(&peer.socket);
        let sequence = packets[0].sequence().unwrap();
        assert_eq!(
            &packets[0].data().unwrap()[..8],
            &[0, 0, 0, 16, 0, 13, 0, 0]
        );
        assert_eq!(packets[0].data().unwrap().len(), 24);
        send(&peer.socket, &[Packet::ack(9, sequence.wrapping_add(1))]);
        send(
            &peer.socket,
            &[Packet::new(Kind::SwitchAck, vec![0, 9, 0, 2])],
        );
        let mut body = 9u16.to_be_bytes().to_vec();
        body.extend(sequence.wrapping_add(1).to_be_bytes());
        send(&peer.socket, &[Packet::new(Kind::SwitchAck, body)]);
        peer
    });
    let (mut client, token) = open(client, config());
    let sequence = client.request_switch(deadline(), &token).unwrap();
    let first = client.poll(deadline(), &token).unwrap().unwrap();
    assert_eq!(first, Event::Acknowledged(sequence.wrapping_add(1)));
    let second = client.poll(deadline(), &token).unwrap().unwrap();
    assert_eq!(
        second,
        Event::SwitchAcknowledged {
            remote_next: 9,
            local_next: 0
        }
    );
    assert_eq!(client.stats().rejected, 1);
    let _peer = peer.join().unwrap();
}
#[test]
fn exhaustion_gap_timeout_and_cancel_close_socket_and_queues() {
    for failure in 0..3 {
        let (client, socket) = sockets();
        let (release, released) = std::sync::mpsc::channel();
        let peer = std::thread::spawn(move || {
            let peer = Peer::handshake(socket, 10, false);
            if failure == 1 {
                send(&peer.socket, &[Packet::data_packet(11, b"gap").unwrap()]);
            }
            released.recv_timeout(Duration::from_secs(2)).unwrap();
            peer
        });
        let mut config = config();
        config.retries = 1;
        config.resend = Duration::from_millis(10);
        config.gap_timeout = Duration::from_millis(20);
        let (mut client, token) = open(client, config);
        if failure == 0 {
            client.send_data(b"retry", deadline(), &token).unwrap();
        }
        if failure == 2 {
            token.cancel();
        }
        let error = client.poll(deadline(), &token).unwrap_err();
        match failure {
            0 => assert!(matches!(error, RemoteError::Exhausted(0))),
            1 => assert!(matches!(error, RemoteError::Timeout("接收缺口"))),
            _ => assert!(matches!(error, RemoteError::Cancelled)),
        }
        assert!(client.is_closed());
        assert_eq!(client.pending_packets(), 0);
        assert!(client.take_event().is_none());
        assert!(client.local_addr().is_err());
        release.send(()).unwrap();
        let _peer = peer.join().unwrap();
    }
}
#[test]
fn handshake_uses_total_deadline_and_cancellation_is_prompt() {
    for cancel in [false, true] {
        let (socket, _peer) = sockets();
        let token = CancellationToken::default();
        if cancel {
            token.cancel();
        }
        let mut client = Connection::new(socket, config()).unwrap();
        let now = Instant::now();
        let result = client.handshake(
            HandshakeSeed {
                sequence: 1,
                header: 2,
            },
            now + Duration::from_millis(15),
            &token,
        );
        if cancel {
            assert!(matches!(result, Err(RemoteError::Cancelled)));
        } else {
            assert!(matches!(result, Err(RemoteError::Timeout(_))));
        }
        assert!(now.elapsed() < Duration::from_millis(100));
        assert!(client.is_closed());
    }
}
#[test]
fn session_finish_preserves_socket_and_fragmented_stream_writes_keep_byte_order() {
    let (socket, peer_socket) = sockets();
    let local = socket.local_addr().unwrap();
    let input: Vec<u8> = (0..65544).map(|i| i as u8).collect();
    let expected = input.clone();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(peer_socket, 30, false);
        let mut bytes = Vec::new();
        while bytes.len() < expected.len() {
            bytes.extend(peer.data());
        }
        assert_eq!(bytes, expected);
        peer.write(b"response");
        peer.wait_ack(peer.local);
        peer.finish()
    });
    let (client, token) = open(socket, config());
    let mut stream = RudpStream::new(client, token).unwrap();
    let mut output = [0; 8];
    assert_eq!(
        stream.read(&mut output).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    stream.write_all(&input).unwrap();
    stream.read_exact(&mut output).unwrap();
    assert_eq!(&output, b"response");
    stream.finish_http(deadline()).unwrap();
    let socket = stream.into_socket().unwrap();
    assert_eq!(socket.local_addr().unwrap(), local);
    let _peer = peer.join().unwrap();
}
#[test]
fn overlapping_piggy_ack_keeps_payload_and_event_budget_failure_closes() {
    for pressure in [false, true] {
        let (socket, peer_socket) = sockets();
        let peer = std::thread::spawn(move || {
            let peer = Peer::handshake(peer_socket, 1, false);
            if pressure {
                send(
                    &peer.socket,
                    &[
                        Packet::data_packet(1, b"one").unwrap(),
                        Packet::data_packet(2, b"two").unwrap(),
                    ],
                );
            } else {
                send(
                    &peer.socket,
                    &[Packet::new(Kind::Data2, vec![0, 1, 0x7f, 0xff, 8])],
                );
            }
            peer
        });
        let mut config = config();
        if pressure {
            config.events = 1;
        }
        let (mut client, token) = open(socket, config);
        if pressure {
            assert!(matches!(
                client.poll(deadline(), &token),
                Err(RemoteError::Backpressure)
            ));
            assert!(client.is_closed());
        } else {
            let event = client.poll(deadline(), &token).unwrap().unwrap();
            assert!(
                matches!(event, Event::Data { bytes, kind: Kind::Data2, .. } if bytes == vec![0x7f,0xff,8])
            );
        }
        let _peer = peer.join().unwrap();
    }
}

#[test]
fn duplicate_sequence_with_same_payload_across_data_kinds_is_accepted() {
    let (socket, peer_socket) = sockets();
    let peer = std::thread::spawn(move || {
        let peer = Peer::handshake(peer_socket, 1, false);
        let mut data8 = vec![0, 1];
        data8.extend_from_slice(&peer.remote.to_be_bytes());
        data8.extend_from_slice(&[0, 0, 0, 0]);
        data8.extend_from_slice(b"hello");
        send(&peer.socket, &[Packet::new(Kind::Data8, data8)]);
        send(&peer.socket, &[Packet::data_packet(1, b"hello").unwrap()]);
        peer
    });
    let (mut client, token) = open(socket, config());
    let event = client.poll(deadline(), &token).unwrap().unwrap();
    assert!(matches!(event, Event::Data { bytes, .. } if bytes == b"hello"));
    let _peer = peer.join().unwrap();
    let _ = client.poll(Instant::now() + Duration::from_millis(80), &token);
    assert!(!client.is_closed());
    assert_eq!(client.stats().duplicate, 1);
}
