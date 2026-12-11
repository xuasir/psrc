#![allow(dead_code)]
use psengine_remote::rudp::{
    wire::{self, Kind, Packet},
    Config,
};
use std::{
    collections::VecDeque,
    net::UdpSocket,
    time::{Duration, Instant},
};
pub fn config() -> Config {
    Config {
        handshake_wait: Duration::from_millis(20),
        io_poll: Duration::from_millis(1),
        resend: Duration::from_millis(20),
        ..Config::default()
    }
}
pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
pub fn sockets() -> (UdpSocket, UdpSocket) {
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(peer.local_addr().unwrap()).unwrap();
    peer.connect(client.local_addr().unwrap()).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    (client, peer)
}
pub fn receive(socket: &UdpSocket) -> (Vec<u8>, Vec<Packet>) {
    let mut bytes = [0; 65536];
    let n = socket.recv(&mut bytes).unwrap();
    (bytes[..n].to_vec(), wire::parse(&bytes[..n]).unwrap())
}
pub fn send(socket: &UdpSocket, packets: &[Packet]) {
    socket.send(&wire::encode(packets).unwrap()).unwrap();
}
pub struct Peer {
    pub socket: UdpSocket,
    pub init_sequence: u16,
    pub header_id: u32,
    pub local: u16,
    pub remote: u16,
    queue: VecDeque<Packet>,
    bytes: Vec<u8>,
}
impl Peer {
    pub fn handshake(socket: UdpSocket, next: u16, retry: bool) -> Self {
        let (_, packets) = loop {
            let received = receive(&socket);
            if received.1[0].kind == Kind::Init {
                break received;
            }
        };
        assert_eq!(packets[0].kind, Kind::Init);
        let init = &packets[0];
        let init_sequence = init.sequence().unwrap();
        let header_id = u32::from_be_bytes(init.body[8..12].try_into().unwrap());
        if retry {
            let packet = &receive(&socket).1[0];
            assert_eq!(packet.sequence(), Some(init_sequence.wrapping_add(1)));
            assert_eq!(packet.kind, Kind::Init);
            assert_eq!(packet.body[2..], init.body[2..]);
        }
        let mut body = vec![0; 8];
        body.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        send(&socket, &[Packet::new(Kind::InitResponse, body)]);
        let (_, packets) = loop {
            let received = receive(&socket);
            if received.1[0].kind == Kind::Cookie {
                break received;
            }
        };
        assert_eq!(packets[0].kind, Kind::Cookie);
        assert_eq!(&packets[0].body[2..14], &init.body[2..14]);
        assert_eq!(&packets[0].body[14..], &[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut sequence = packets[0].sequence().unwrap();
        if retry {
            let packet = &receive(&socket).1[0];
            sequence = sequence.wrapping_add(1);
            assert_eq!(packet.kind, Kind::Cookie);
            assert_eq!(packet.sequence(), Some(sequence));
            assert_eq!(packet.body[2..], packets[0].body[2..]);
        }
        let remote = sequence.wrapping_add(1);
        send(
            &socket,
            &[Packet::new(
                Kind::CookieResponse,
                next.wrapping_sub(1).to_be_bytes().to_vec(),
            )],
        );
        Self {
            socket,
            header_id,
            init_sequence,
            local: next,
            remote,
            queue: VecDeque::new(),
            bytes: Vec::new(),
        }
    }
    fn packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.queue.extend(receive(&self.socket).1);
        }
    }
    pub fn data(&mut self) -> Vec<u8> {
        let data = self.data_without_ack();
        send(&self.socket, &[Packet::ack(self.local, self.remote)]);
        data
    }
    pub fn data_without_ack(&mut self) -> Vec<u8> {
        loop {
            let p = self.packet();
            if let Some(bytes) = p.data() {
                let sequence = p.sequence().unwrap();
                if sequence == self.remote {
                    self.remote = self.remote.wrapping_add(1);
                    return bytes.to_vec();
                }
                send(&self.socket, &[Packet::ack(self.local, self.remote)]);
            }
        }
    }
    pub fn header(&mut self) -> String {
        loop {
            if let Some(i) = self.bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                let header = self.bytes.drain(..i + 4).collect::<Vec<_>>();
                return String::from_utf8(header).unwrap();
            }
            let bytes = self.data();
            self.bytes.extend(bytes);
        }
    }
    pub fn read_bytes(&mut self, count: usize) -> Vec<u8> {
        while self.bytes.len() < count {
            let bytes = self.data();
            self.bytes.extend(bytes);
        }
        self.bytes.drain(..count).collect()
    }
    pub fn frame(&mut self) -> (u16, Vec<u8>) {
        loop {
            if self.bytes.len() >= 8 {
                let n = u32::from_be_bytes(self.bytes[..4].try_into().unwrap()) as usize;
                assert!(n <= 65536);
                if self.bytes.len() >= n + 8 {
                    let kind = u16::from_be_bytes(self.bytes[4..6].try_into().unwrap());
                    let payload = self.bytes[8..n + 8].to_vec();
                    self.bytes.drain(..n + 8);
                    return (kind, payload);
                }
            }
            let bytes = self.data();
            self.bytes.extend(bytes);
        }
    }
    pub fn wait_ack(&mut self, next: u16) {
        loop {
            let packets = receive(&self.socket).1;
            let mut done = false;
            for packet in packets {
                if packet.kind == Kind::Ack && packet.acknowledgment() == Some(next) {
                    done = true;
                } else if packet.data().is_some() {
                    self.queue.push_back(packet);
                }
            }
            if done {
                return;
            }
        }
    }
    pub fn write(&mut self, bytes: &[u8]) {
        for group in bytes.chunks(8000) {
            for chunk in group.chunks(1000) {
                send(
                    &self.socket,
                    &[Packet::data_packet(self.local, chunk).unwrap()],
                );
                self.local = self.local.wrapping_add(1);
            }
            self.wait_ack(self.local);
        }
    }
    pub fn finish(self) -> UdpSocket {
        send(&self.socket, &[Packet::new(Kind::Finish, vec![])]);
        self.socket
    }
}
