use super::*;

#[test]
fn signal_queue_applies_a_capacity_limit_and_reuses_freed_space() {
    let (mut source, sink) = crate::QueueControlSignalSource::new();
    for _ in 0..crate::CONTROL_SIGNAL_QUEUE_CAPACITY {
        sink.push_signal(crate::ControlSignal::Authenticated)
            .unwrap();
    }
    assert!(matches!(
        sink.push_signal(crate::ControlSignal::Authenticated),
        Err(crate::ControlProtocolError::Unavailable)
    ));
    source.poll_signal().unwrap();
    sink.push_signal(crate::ControlSignal::Authenticated)
        .unwrap();
    source.reset().unwrap();
    assert!(source.poll_signal().unwrap().is_none());
}
