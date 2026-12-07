//! 可靠分片事务与确定性属性，契约见 docs/protocol/takion.md。
use psengine_takion::{reliable::*, wire::*, TakionError};
use std::{cell::RefCell, time::Duration};

fn fragment(sequence: u32, channel: u16, last: bool, body: &[u8]) -> DataFragment {
    DataFragment {
        sequence,
        channel,
        last,
        body: body.to_vec(),
    }
}
fn assert_rejected_atomically(r: &mut ReliableReceiver, f: DataFragment) {
    let bytes = r.retained_bytes();
    let before = r.ack();
    assert!(r.receive(f).is_err());
    assert_eq!(r.retained_bytes(), bytes);
    assert_eq!(r.ack(), before);
}
#[test]
fn invalid_first_fragment_and_message_overflow_preserve_receiver_state() {
    for start in [0, 99, u32::MAX] {
        let config = ReliabilityConfig {
            message_limit: 4,
            ..Default::default()
        };
        let mut r = ReliableReceiver::new(start, config).unwrap();
        assert_rejected_atomically(&mut r, fragment(start, 1, false, &[]));
        assert_rejected_atomically(&mut r, fragment(start, 1, false, &[7, 1, 2, 3, 4, 5]));
        r.receive(fragment(start, 1, false, &[7, 1, 2, 3])).unwrap();
        assert_rejected_atomically(&mut r, fragment(start.wrapping_add(1), 1, true, &[4, 5]));
        let out = r
            .receive(fragment(start.wrapping_add(1), 1, true, &[4]))
            .unwrap();
        assert_eq!(out[0].payload, [1, 2, 3, 4]);
        assert_eq!(r.retained_bytes(), 0);
    }
}
#[test]
fn channel_capacity_failure_preserves_other_channels_and_sequence() {
    let config = ReliabilityConfig {
        channel_limit: 1,
        ..Default::default()
    };
    let mut r = ReliableReceiver::new(9, config).unwrap();
    r.receive(fragment(9, 1, false, &[7, 1])).unwrap();
    assert_rejected_atomically(&mut r, fragment(10, 2, false, &[8, 2]));
    let out = r.receive(fragment(10, 1, true, &[3])).unwrap();
    assert_eq!(out[0].payload, [1, 3]);
}
#[test]
fn invalid_buffered_continuation_keeps_the_entire_contiguous_batch() {
    let config = ReliabilityConfig {
        message_limit: 4,
        ..Default::default()
    };
    let mut r = ReliableReceiver::new(9, config).unwrap();
    r.receive(fragment(10, 1, true, &[2, 3, 4, 5])).unwrap();
    assert_rejected_atomically(&mut r, fragment(9, 1, false, &[7, 1]));
    assert_eq!(r.ack().gaps, [Gap { start: 2, end: 2 }]);
}
#[test]
fn deterministic_fragment_permutations_deliver_once_across_wrap_and_mtu() {
    for seed in 0u32..256 {
        let start = u32::MAX.wrapping_sub(seed % 40);
        let mtu = [40, 80, 128, 1454][seed as usize % 4];
        let payload = (0..seed as usize * 7 % 513)
            .map(|n| n.wrapping_mul(31) as u8)
            .collect::<Vec<_>>();
        let config = ReliabilityConfig {
            pending_limit: 64,
            receive_packet_limit: 64,
            ..Default::default()
        };
        let mut s = ReliableSender::new(start, 1_000_000, config.clone()).unwrap();
        let (_, last) = s.enqueue(1, 7, &payload, mtu).unwrap();
        let packets = RefCell::new(Vec::new());
        s.transmit(
            Duration::ZERO,
            |f, _| {
                let mut b = vec![u8::from(f.last)];
                b.extend(f.encode());
                Ok(b)
            },
            |b| {
                packets.borrow_mut().push(b.to_vec());
                Ok(())
            },
        )
        .unwrap();
        let mut r = ReliableReceiver::new(start, config).unwrap();
        let mut delivered = Vec::new();
        for b in packets.borrow().iter().rev() {
            let f = DataFragment::parse(b[0], &b[1..]).unwrap();
            delivered.extend(r.receive(f.clone()).unwrap());
            delivered.extend(r.receive(f).unwrap());
        }
        assert_eq!(delivered.len(), 1, "seed={seed}");
        assert_eq!(delivered[0].payload, payload);
        assert_eq!(
            (delivered[0].first_sequence, delivered[0].last_sequence),
            (start, last)
        );
        assert_eq!(r.retained_bytes(), 0);
        s.acknowledge(&r.ack()).unwrap();
        assert!(s.idle());
    }
}
#[test]
fn failed_send_reuses_prepared_bytes_and_failed_prepare_keeps_queue() {
    let mut s = ReliableSender::new(9, 1000, Default::default()).unwrap();
    s.enqueue(1, 7, &[1, 2], 40).unwrap();
    assert!(s
        .transmit(
            Duration::ZERO,
            |_, _| Err(TakionError::Backpressure),
            |_| Ok(())
        )
        .is_err());
    assert_eq!((s.pending_count(), s.queued_count()), (0, 1));
    let prepared = RefCell::new(0);
    let bytes = RefCell::new(Vec::new());
    assert!(s
        .transmit(
            Duration::ZERO,
            |f, _| {
                *prepared.borrow_mut() += 1;
                Ok(f.encode())
            },
            |b| {
                *bytes.borrow_mut() = b.to_vec();
                Err(TakionError::Backpressure)
            }
        )
        .is_err());
    s.transmit(
        Duration::ZERO,
        |_, _| panic!("已准备报文应复用"),
        |b| {
            assert_eq!(b, *bytes.borrow());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(*prepared.borrow(), 1);
    assert_eq!((s.pending_count(), s.queued_count()), (1, 0));
}
