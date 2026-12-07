//! 开发验证复用正式Connection，所有UDP端点限定回环、64步及100ms预算。
use app_core::CancellationToken;
use psengine_remote::{
    rudp::{
        wire::{self, Kind, Packet},
        Config, Connection, Event, HandshakeSeed,
    },
    RemoteError,
};
use std::{
    collections::BTreeMap,
    net::UdpSocket,
    time::{Duration, Instant},
};
#[derive(Debug, Default)]
pub struct Observation {
    pub data: usize,
    pub acknowledgments: usize,
    pub switched: usize,
    pub duplicate: u64,
    pub rejected: u64,
    pub pressure: usize,
    pub finished: bool,
    pub failed: bool,
}
pub fn exercise(data: &[u8]) -> Observation {
    let mut observed = Observation::default();
    if data.len() > 4096 {
        return observed;
    }
    let Ok(local) = UdpSocket::bind("127.0.0.1:0") else {
        return observed;
    };
    let Ok(peer) = UdpSocket::bind("127.0.0.1:0") else {
        return observed;
    };
    local.connect(peer.local_addr().unwrap()).unwrap();
    peer.connect(local.local_addr().unwrap()).unwrap();
    peer.set_nonblocking(true).unwrap();
    let config = Config {
        handshake_wait: Duration::from_millis(5),
        io_poll: Duration::from_millis(1),
        resend: Duration::from_millis(100),
        gap_timeout: Duration::from_millis(100),
        send_packets: 4,
        receive_packets: 8,
        send_bytes: 128,
        receive_bytes: 128,
        events: 8,
        event_bytes: 128,
        datagram: 128,
        ..Default::default()
    };
    let token = CancellationToken::default();
    let end = Instant::now() + Duration::from_millis(100);
    // 固定合法握手回应预置到真实UDP队列，变异集中于运行状态。
    let mut response = vec![0; 8];
    response.extend([1; 8]);
    peer.send(&wire::encode(&[Packet::new(Kind::InitResponse, response)]).unwrap())
        .unwrap();
    peer.send(&wire::encode(&[Packet::new(Kind::CookieResponse, vec![0xff, 0xfd])]).unwrap())
        .unwrap();
    let mut connection = Connection::new(local, config).unwrap();
    if connection
        .handshake(
            HandshakeSeed {
                sequence: 0xfffd,
                header: 1,
            },
            end,
            &token,
        )
        .is_err()
    {
        return observed;
    }
    let mut original = BTreeMap::new();
    let mut last = None;
    let mut next = 0xfffeu16;
    for row in data.chunks(8).take(64) {
        if row.len() < 4
            || Instant::now() >= end
            || connection.is_closed()
            || connection.is_finished()
        {
            break;
        }
        let deadline = end.min(Instant::now() + Duration::from_millis(2));
        let mut outgoing = None;
        match row[0] % 10 {
            0 => {
                let pending = connection.pending_packets();
                if let Err(RemoteError::Backpressure) =
                    connection.send_data(&row[3..], deadline, &token)
                {
                    assert_eq!(connection.pending_packets(), pending);
                    observed.pressure += 1;
                }
            }
            1 => {
                let packet =
                    Packet::data_packet(0xfffeu16.wrapping_add((row[1] % 16) as u16), &row[3..])
                        .unwrap();
                let bytes = wire::encode(&[packet]).unwrap();
                last = Some(bytes.clone());
                outgoing = Some(bytes);
            }
            2 => {
                outgoing = Some(
                    wire::encode(&[Packet::ack(
                        0xfffe,
                        0xffffu16.wrapping_add((row[1] % 16) as u16),
                    )])
                    .unwrap(),
                )
            }
            3 => outgoing = Some(row[1..].to_vec()),
            4 => outgoing = last.clone(),
            5 => {
                outgoing =
                    Some(wire::encode(&[Packet::new(Kind::Finish, row[3..].to_vec())]).unwrap())
            }
            6 => {
                let _ = connection.request_switch(end, &token);
            }
            7 => token.cancel(),
            8 => {
                let mut body = 0xfffeu16.to_be_bytes().to_vec();
                body.extend(0xffffu16.wrapping_add((row[1] % 16) as u16).to_be_bytes());
                outgoing = Some(wire::encode(&[Packet::new(Kind::SwitchAck, body)]).unwrap());
            }
            _ => {}
        }
        if let Some(bytes) = outgoing {
            peer.send(&bytes).unwrap();
        }
        // poll在有限窗口内等待真实UDP送达；单次非阻塞pump会遗漏最后一个数据报。
        loop {
            match connection.poll(deadline, &token) {
                Err(_) => {
                    observed.failed = true;
                    assert!(connection.is_closed());
                    assert!(connection.local_addr().is_err());
                    assert_eq!(connection.pending_packets(), 0);
                    assert!(connection.take_event().is_none());
                    break;
                }
                Ok(None) => break,
                Ok(Some(event)) => match event {
                    Event::Data {
                        sequence, bytes, ..
                    } => {
                        assert_eq!(sequence, next);
                        next = next.wrapping_add(1);
                        assert!(bytes.len() <= 128);
                        observed.data += 1;
                    }
                    Event::Acknowledged(_) => observed.acknowledgments += 1,
                    Event::SwitchAcknowledged { .. } => observed.switched += 1,
                    Event::Finished { .. } => observed.finished = true,
                    _ => {}
                },
            }
        }
        if observed.failed {
            break;
        }
        assert!(connection.pending_packets() <= 4);
        let mut bytes = [0; 4096];
        for _ in 0..16 {
            let Ok(size) = peer.recv(&mut bytes) else {
                break;
            };
            let packets = wire::parse(&bytes[..size]).unwrap();
            for packet in packets
                .into_iter()
                .filter(|p| p.kind.data_offset().is_some())
            {
                let sequence = packet.sequence().unwrap();
                let payload = packet.data().unwrap().to_vec();
                if let Some(old) = original.insert(sequence, payload.clone()) {
                    assert_eq!(old, payload);
                }
            }
        }
    }
    observed.duplicate = connection.stats().duplicate;
    observed.rejected = connection.stats().rejected;
    connection.close();
    assert!(connection.local_addr().is_err());
    assert_eq!(connection.pending_packets(), 0);
    assert!(connection.take_event().is_none());
    observed
}
