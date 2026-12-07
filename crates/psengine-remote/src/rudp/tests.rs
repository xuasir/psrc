use super::{
    reliable::{Receiver, Sender},
    wire::Packet,
    *,
};
use std::time::Instant;
#[test]
fn cumulative_ack_crosses_zero_and_keeps_future_and_ambiguous_ack_transactional() {
    let mut sender = Sender::new(0xfffe);
    let config = Config::default();
    let now = Instant::now();
    for i in 0..3 {
        assert_eq!(
            sender.push(vec![i], &config, now).unwrap(),
            0xfffeu16.wrapping_add(i as u16)
        );
    }
    assert!(matches!(
        sender.acknowledgment(2),
        Err(RemoteError::FutureAck)
    ));
    assert!(matches!(
        sender.acknowledgment(0x8001),
        Err(RemoteError::Ambiguous)
    ));
    assert_eq!(sender.packets.len(), 3);
    assert_eq!(sender.bytes, 3);
    assert_eq!(sender.acknowledgment(0).unwrap(), vec![0xffff, 0]);
    assert!(sender.acknowledgment(0).unwrap().is_empty());
    assert!(sender.acknowledgment(0xfffe).unwrap().is_empty());
    assert_eq!(sender.acknowledgment(1).unwrap(), vec![1]);
    assert_eq!(sender.bytes, 0);
}
#[test]
fn sender_backpressure_preserves_original_bytes_and_sequence() {
    let config = Config {
        send_packets: 1,
        ..Config::default()
    };
    let mut sender = Sender::new(9);
    let now = Instant::now();
    sender.push(vec![1, 2, 3], &config, now).unwrap();
    assert!(matches!(
        sender.push(vec![4], &config, now),
        Err(RemoteError::Backpressure)
    ));
    assert_eq!(sender.next, 10);
    assert_eq!(&*sender.packets[0].bytes, &[1, 2, 3]);
    sender.acknowledgment(10).unwrap();
    assert_eq!(sender.push(vec![4], &config, now).unwrap(), 10);
}
#[test]
fn receive_orders_cross_zero_and_checks_conflicting_duplicates() {
    let config = Config::default();
    let now = Instant::now();
    let mut receiver = Receiver::new(Some(0xfffe));
    for sequence in [0, 0xffff] {
        assert!(receiver
            .receive(
                &Packet::data_packet(sequence, &sequence.to_be_bytes()).unwrap(),
                &config,
                now
            )
            .unwrap()
            .0
            .is_empty());
    }
    let events = receiver
        .receive(
            &Packet::data_packet(0xfffe, &[0xff, 0xfe]).unwrap(),
            &config,
            now,
        )
        .unwrap()
        .0;
    let sequence = events
        .into_iter()
        .map(|e| match e {
            Event::Data { sequence, .. } => sequence,
            _ => unreachable!(),
        })
        .collect::<Vec<_>>();
    assert_eq!(sequence, vec![0xfffe, 0xffff, 0]);
    assert_eq!(receiver.next, Some(1));
    assert!(
        receiver
            .receive(&Packet::data_packet(0, &[0, 0]).unwrap(), &config, now)
            .unwrap()
            .1
    );
    assert!(matches!(
        receiver.receive(&Packet::data_packet(0, &[1]).unwrap(), &config, now),
        Err(RemoteError::Phase(_))
    ));
}
#[test]
fn receive_window_and_duplicate_traffic_keep_fixed_gap_deadline() {
    let config = Config {
        receive_packets: 2,
        gap_timeout: Duration::from_millis(20),
        ..Config::default()
    };
    let now = Instant::now();
    let mut receiver = Receiver::new(Some(10));
    let packet = Packet::data_packet(11, b"ahead").unwrap();
    receiver.receive(&packet, &config, now).unwrap();
    receiver
        .receive(&packet, &config, now + Duration::from_millis(19))
        .unwrap();
    assert!(receiver.stalled(now + Duration::from_millis(20), &config));
    assert!(matches!(
        receiver.receive(&Packet::data_packet(12, b"window").unwrap(), &config, now),
        Err(RemoteError::ReceiveWindow)
    ));
    assert!(matches!(
        receiver.receive(
            &Packet::data_packet(0x800a, b"ambiguous").unwrap(),
            &config,
            now
        ),
        Err(RemoteError::Ambiguous)
    ));
    assert_eq!(
        receiver
            .receive(&Packet::data_packet(10, b"missing").unwrap(), &config, now)
            .unwrap()
            .0
            .len(),
        2
    );
    assert!(!receiver.stalled(now + Duration::from_secs(1), &config));
}
