#![allow(dead_code)]
use psengine_takion::{
    protocol::Message, reliable::*, security::PacketSecurity, wire::*, ConnectionConfig,
};
use std::{
    collections::VecDeque,
    net::{SocketAddr, UdpSocket},
    time::Duration,
};
pub fn config() -> ConnectionConfig {
    ConnectionConfig {
        handshake_timeout: Duration::from_secs(1),
        handshake_retry: Duration::from_millis(40),
        io_poll: Duration::from_millis(2),
        ..Default::default()
    }
}
pub struct Host {
    pub socket: UdpSocket,
    pub peer: SocketAddr,
    pub client_tag: u32,
    pub tag: u32,
    pub security: PacketSecurity,
    receiver: ReliableReceiver,
    sender: ReliableSender,
    messages: VecDeque<Message>,
}
impl Host {
    pub fn take_message(&mut self) -> Option<Message> {
        self.messages.pop_front()
    }
    pub fn accept(socket: UdpSocket, drop_first: bool) -> Self {
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut b = vec![0; 65_536];
        let (_, mut peer) = socket.recv_from(&mut b).unwrap();
        if drop_first {
            let (n, p) = socket.recv_from(&mut b).unwrap();
            peer = p;
            b.truncate(n);
        } else {
            let length = u16::from_be_bytes(b[15..17].try_into().unwrap()) as usize + 13;
            b.truncate(length);
        }
        let p = ControlPacket::parse(&b).unwrap();
        assert_eq!(p.chunk, Chunk::Init);
        assert_eq!(p.tag, 0);
        let client = InitParameters::parse(p.payload).unwrap();
        assert_eq!(client.outbound, 100);
        assert_eq!(client.inbound, 100);
        assert_eq!(client.window, 0x19000);
        let tag = 0x55667788;
        let mut params = InitParameters::client(tag);
        params.initial_sequence = tag ^ 65536;
        let ack = InitAck {
            parameters: params,
            cookie: [3; 32],
        };
        let wrong = control_packet(client.tag + 1, 0, Chunk::InitAck, 0, &ack.encode()).unwrap();
        socket.send_to(&wrong, peer).unwrap();
        let good = control_packet(client.tag, 0, Chunk::InitAck, 0, &ack.encode()).unwrap();
        socket.send_to(&good, peer).unwrap();
        b.resize(65_536, 0);
        let (n, p) = socket.recv_from(&mut b).unwrap();
        assert_eq!(p, peer);
        let p = ControlPacket::parse(&b[..n]).unwrap();
        assert_eq!(p.chunk, Chunk::Cookie);
        assert_eq!(p.tag, tag);
        assert_eq!(p.payload, &[3; 32]);
        socket.send_to(&good, peer).unwrap();
        socket
            .send_to(
                &control_packet(client.tag, 0, Chunk::CookieAck, 0, &[]).unwrap(),
                peer,
            )
            .unwrap();
        Self {
            socket,
            peer,
            client_tag: client.tag,
            tag,
            security: PacketSecurity::default(),
            receiver: ReliableReceiver::new(client.tag, ReliabilityConfig::default()).unwrap(),
            sender: ReliableSender::new(tag, client.window, ReliabilityConfig::default()).unwrap(),
            messages: VecDeque::new(),
        }
    }
    pub fn read_raw(&self) -> Vec<u8> {
        let mut b = vec![0; 65_536];
        let (n, p) = self.socket.recv_from(&mut b).unwrap();
        assert_eq!(p, self.peer);
        b.truncate(n);
        b
    }
    pub fn handle(&mut self, bytes: &[u8]) {
        let p = ControlPacket::parse(bytes).unwrap();
        assert_eq!(p.tag, self.tag);
        match p.chunk {
            Chunk::Cookie => {}
            Chunk::Ack => {
                if self.security.enabled() && p.mac != [0; 4] {
                    let opened = self.security.open(bytes, None).unwrap();
                    self.security.commit(&opened);
                }
                let ack = DataAck::parse(p.payload).unwrap();
                self.sender.acknowledge(&ack).unwrap();
            }
            Chunk::Data => {
                let opened = self.security.open(bytes, None).unwrap();
                let f = DataFragment::parse(p.flags, &opened.bytes[17..]).unwrap();
                for d in self.receiver.receive(f).unwrap() {
                    assert_eq!(d.kind, 0);
                    self.messages
                        .push_back(Message::decode(&d.payload).unwrap());
                }
                self.security.commit(&opened);
                let ack = self.receiver.ack().encode().unwrap();
                let pos = self.security.reserve(17 + ack.len()).unwrap();
                let mut packet = control_packet(self.client_tag, pos, Chunk::Ack, 0, &ack).unwrap();
                self.security.seal(&mut packet, pos, None).unwrap();
                self.socket.send_to(&packet, self.peer).unwrap();
            }
            _ => panic!("unexpected {:?}", p.chunk),
        }
    }
    pub fn read_message(&mut self) -> Message {
        loop {
            if let Some(m) = self.messages.pop_front() {
                return m;
            }
            let b = self.read_raw();
            self.handle(&b);
        }
    }
    pub fn send_message(&mut self, m: Message) {
        self.send_data(1, 0, &m.encode().unwrap());
    }
    pub fn send_data(&mut self, channel: u16, kind: u8, payload: &[u8]) {
        self.sender.enqueue(channel, kind, payload, 1404).unwrap();
        let security = &mut self.security;
        let tag = self.client_tag;
        let socket = &self.socket;
        let peer = self.peer;
        self.sender
            .transmit(
                Duration::ZERO,
                |f, size| {
                    let pos = security.reserve(size)?;
                    let mut b =
                        control_packet(tag, pos, Chunk::Data, u8::from(f.last), &f.encode())?;
                    security.seal(&mut b, pos, None)?;
                    Ok(b)
                },
                |b| {
                    socket.send_to(b, peer)?;
                    Ok(())
                },
            )
            .unwrap();
    }
    pub fn send_video_unit(
        &mut self,
        index: u16,
        frame: u16,
        unit: u16,
        total: u16,
        fec: u16,
        payload: &[u8],
    ) {
        let pos = self.security.reserve(payload.len() + 16).unwrap();
        let mut packet = vec![0; 21];
        packet[0] = 2;
        packet[1..3].copy_from_slice(&index.to_be_bytes());
        packet[3..5].copy_from_slice(&frame.to_be_bytes());
        let units = (u32::from(unit) << 21) | (u32::from(total - 1) << 10) | u32::from(fec);
        packet[5..9].copy_from_slice(&units.to_be_bytes());
        packet[9] = 1;
        packet[14..18].copy_from_slice(&(pos as u32).to_be_bytes());
        packet.extend_from_slice(payload);
        let end = packet.len();
        self.security.seal(&mut packet, pos, Some(21..end)).unwrap();
        self.socket.send_to(&packet, self.peer).unwrap();
    }
    pub fn send_av(
        &mut self,
        video: bool,
        frame: u16,
        payload: &[u8],
        version: psengine_takion::TakionVersion,
    ) {
        let offset = if video {
            21
        } else if version == psengine_takion::TakionVersion::Probe {
            18
        } else if version == psengine_takion::TakionVersion::Ps5 {
            20
        } else {
            19
        };
        let mut b = vec![0; offset];
        b[0] = if video { 2 } else { 3 };
        b[1..3].copy_from_slice(&1u16.to_be_bytes());
        b[3..5].copy_from_slice(&frame.to_be_bytes());
        b[9] = if video { 1 } else { 5 };
        if !video && version != psengine_takion::TakionVersion::Probe {
            b[5..9].copy_from_slice(&(((payload.len() as u32) << 8) | 1).to_be_bytes());
        }
        b.extend(payload);
        let pos = self.security.reserve(payload.len() + 16).unwrap();
        b[14..18].copy_from_slice(&(pos as u32).to_be_bytes());
        let end = b.len();
        self.security
            .seal(
                &mut b,
                pos,
                if self.security.enabled() {
                    Some(offset..end)
                } else {
                    None
                },
            )
            .unwrap();
        self.socket.send_to(&b, self.peer).unwrap();
    }
}
