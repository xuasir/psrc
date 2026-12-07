use psengine_takion::{reliable::*, wire::*, TakionError};
use std::{cell::RefCell, time::Duration};
#[test]
fn window_future_ack_selective_ack_and_exact_retransmission() {
    let config = ReliabilityConfig {
        retransmit_limit: 1,
        ..Default::default()
    };
    let mut s = ReliableSender::new(u32::MAX, 500, config).unwrap();
    let (first, last) = s.enqueue(1, 0, &vec![5; 700], 300).unwrap();
    assert_eq!((first, last), (u32::MAX, 1));
    let sent = RefCell::new(Vec::<Vec<u8>>::new());
    let send = |bytes: &[u8]| {
        sent.borrow_mut().push(bytes.to_vec());
        Ok(())
    };
    let prepare = |f: &DataFragment, _: usize| {
        control_packet(4, 0, Chunk::Data, u8::from(f.last), &f.encode())
    };
    s.transmit(Duration::ZERO, prepare, send).unwrap();
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.queued_count(), 2);
    assert!(matches!(
        s.acknowledge(&DataAck {
            cumulative: 1,
            window: 1000,
            gaps: Vec::new(),
            duplicates: Vec::new()
        }),
        Err(TakionError::FutureAck)
    ));
    assert_eq!(s.pending_count(), 1);
    let ack = DataAck {
        cumulative: u32::MAX,
        window: 1000,
        gaps: Vec::new(),
        duplicates: Vec::new(),
    };
    assert_eq!(s.acknowledge(&ack).unwrap(), [u32::MAX]);
    s.transmit(Duration::ZERO, prepare, send).unwrap();
    assert_eq!(s.pending_count(), 2);
    let selective = DataAck {
        cumulative: u32::MAX,
        window: 1000,
        gaps: vec![Gap { start: 2, end: 2 }],
        duplicates: Vec::new(),
    };
    assert_eq!(s.acknowledge(&selective).unwrap(), [1]);
    assert_eq!(s.pending_count(), 1);
    s.retransmit(Duration::from_millis(200), send).unwrap();
    assert_eq!(sent.borrow()[1], sent.borrow()[3]);
    assert!(matches!(
        s.retransmit(Duration::from_millis(400), send),
        Err(TakionError::RetransmissionExhausted(0))
    ));
}
#[test]
fn out_of_order_fragments_cross_zero_and_duplicate_gaps() {
    let mut r = ReliableReceiver::new(u32::MAX, ReliabilityConfig::default()).unwrap();
    let cont = DataFragment {
        sequence: 0,
        channel: 1,
        last: false,
        body: vec![3, 4],
    };
    assert!(r.receive(cont.clone()).unwrap().is_empty());
    let a = r.ack();
    assert_eq!(a.cumulative, u32::MAX - 1);
    assert_eq!(a.gaps, [Gap { start: 2, end: 2 }]);
    r.receive(cont).unwrap();
    assert_eq!(r.ack().duplicates, [0]);
    r.receive(DataFragment {
        sequence: u32::MAX,
        channel: 1,
        last: false,
        body: vec![7, 1, 2],
    })
    .unwrap();
    let out = r
        .receive(DataFragment {
            sequence: 1,
            channel: 1,
            last: true,
            body: vec![5],
        })
        .unwrap();
    assert_eq!(out[0].kind, 7);
    assert_eq!(out[0].payload, [1, 2, 3, 4, 5]);
    assert_eq!(out[0].first_sequence, u32::MAX);
    assert_eq!(r.retained_bytes(), 0);
    assert_eq!(r.ack().cumulative, 1);
}
#[test]
fn bounded_enqueue_receive_and_gap_validation() {
    let config = ReliabilityConfig {
        queued_packet_limit: 1,
        ..Default::default()
    };
    let mut s = ReliableSender::new(9, 0, config).unwrap();
    assert!(matches!(
        s.enqueue(1, 0, &[3; 100], 50),
        Err(TakionError::Backpressure)
    ));
    assert_eq!(s.queued_count(), 0);
    assert_eq!(s.enqueue(1, 0, &[], 50).unwrap(), (9, 9));
    let mut r = ReliableReceiver::new(9, ReliabilityConfig::default()).unwrap();
    assert!(matches!(
        r.receive(DataFragment {
            sequence: 25,
            channel: 1,
            last: true,
            body: vec![0]
        }),
        Err(TakionError::ReceiveWindow)
    ));
    assert_eq!(r.retained_bytes(), 0);
    assert_eq!(r.ack().cumulative, 8);
    assert!(DataAck {
        cumulative: 0,
        window: 1,
        gaps: vec![Gap { start: 0, end: 1 }],
        duplicates: Vec::new()
    }
    .encode()
    .is_err());
    assert!(sequence_order(0, 0x8000_0000).is_err());
}
