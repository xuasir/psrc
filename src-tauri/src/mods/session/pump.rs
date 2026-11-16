use crate::mods::session::{SessionTransportEventSource, TransportControlEvent};

pub(crate) const TRANSPORT_PUMP_MAX_EVENTS_PER_TICK: usize = 64;

pub(crate) fn pump_transport_events_from_source(
    source: &mut dyn SessionTransportEventSource,
    mut ingest: impl FnMut(TransportControlEvent) -> crate::error::AppResult<()>,
) -> crate::error::AppResult<usize> {
    let mut handled = 0usize;
    loop {
        if handled >= TRANSPORT_PUMP_MAX_EVENTS_PER_TICK {
            break;
        }
        let next = source.poll_event().map_err(|error| {
            crate::error::AppError::Internal(format!("transport event source poll failed: {error}"))
        })?;
        let Some(event) = next else {
            break;
        };
        ingest(event).map_err(|error| {
            crate::error::AppError::Internal(format!("transport event ingest failed: {error}"))
        })?;
        handled = handled.saturating_add(1);
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::{pump_transport_events_from_source, TRANSPORT_PUMP_MAX_EVENTS_PER_TICK};
    use crate::mods::session::{
        create_session_transport_event_bus, NoopSessionTransportEventSource,
        SessionTransportEventSource, TransportControlEvent,
    };

    struct SequencedTransportEventSource {
        events: Vec<crate::error::AppResult<Option<TransportControlEvent>>>,
    }

    impl SessionTransportEventSource for SequencedTransportEventSource {
        fn poll_event(&mut self) -> crate::error::AppResult<Option<TransportControlEvent>> {
            if self.events.is_empty() {
                return Ok(None);
            }
            self.events.remove(0)
        }
    }

    #[test]
    fn pump_transport_events_once_should_return_zero_for_noop_source() {
        let mut source = NoopSessionTransportEventSource;
        let handled = pump_transport_events_from_source(&mut source, |_event| Ok(()))
            .expect("pump should succeed");
        assert_eq!(handled, 0);
    }

    #[test]
    fn pump_transport_events_once_should_process_two_events() {
        let mut source = SequencedTransportEventSource {
            events: vec![
                Ok(Some(TransportControlEvent::Authenticated {
                    host_id: "host-a".to_string(),
                })),
                Ok(Some(TransportControlEvent::TransportRestored {
                    host_id: "host-a".to_string(),
                })),
                Ok(None),
            ],
        };
        let mut ingested = 0usize;
        let handled = pump_transport_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");
        assert_eq!(handled, 2);
        assert_eq!(ingested, 2);
    }

    #[test]
    fn pump_transport_events_once_should_cap_handled_events_per_tick() {
        let mut events = Vec::new();
        for _ in 0..(TRANSPORT_PUMP_MAX_EVENTS_PER_TICK + 5) {
            events.push(Ok(Some(TransportControlEvent::Authenticated {
                host_id: "host-a".to_string(),
            })));
        }
        events.push(Ok(None));
        let mut source = SequencedTransportEventSource { events };

        let mut ingested = 0usize;
        let handled = pump_transport_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");

        assert_eq!(handled, TRANSPORT_PUMP_MAX_EVENTS_PER_TICK);
        assert_eq!(ingested, TRANSPORT_PUMP_MAX_EVENTS_PER_TICK);
    }

    #[test]
    fn pump_transport_events_once_should_continue_remaining_events_next_tick() {
        let mut events = Vec::new();
        for _ in 0..(TRANSPORT_PUMP_MAX_EVENTS_PER_TICK + 3) {
            events.push(Ok(Some(TransportControlEvent::Authenticated {
                host_id: "host-a".to_string(),
            })));
        }
        events.push(Ok(None));
        let mut source = SequencedTransportEventSource { events };

        let mut first_tick = 0usize;
        let handled_first = pump_transport_events_from_source(&mut source, |_event| {
            first_tick = first_tick.saturating_add(1);
            Ok(())
        })
        .expect("first pump should succeed");
        assert_eq!(handled_first, TRANSPORT_PUMP_MAX_EVENTS_PER_TICK);
        assert_eq!(first_tick, TRANSPORT_PUMP_MAX_EVENTS_PER_TICK);

        let mut second_tick = 0usize;
        let handled_second = pump_transport_events_from_source(&mut source, |_event| {
            second_tick = second_tick.saturating_add(1);
            Ok(())
        })
        .expect("second pump should succeed");
        assert_eq!(handled_second, 3);
        assert_eq!(second_tick, 3);
    }

    #[test]
    fn pump_transport_events_once_should_map_source_error_to_internal() {
        let mut source = SequencedTransportEventSource {
            events: vec![Err(crate::error::AppError::InvalidParams(
                "boom".to_string(),
            ))],
        };
        let error = pump_transport_events_from_source(&mut source, |_event| Ok(()))
            .expect_err("pump should fail");
        assert!(matches!(
            error,
            crate::error::AppError::Internal(message) if message.contains("source poll failed")
        ));
    }

    #[test]
    fn pump_transport_events_once_should_consume_channel_source_events() {
        let (mut source, sender) = create_session_transport_event_bus();
        sender
            .send(TransportControlEvent::Authenticated {
                host_id: "host-a".to_string(),
            })
            .expect("first send should succeed");
        sender
            .send(TransportControlEvent::TransportRestored {
                host_id: "host-a".to_string(),
            })
            .expect("second send should succeed");

        let mut ingested = 0usize;
        let handled = pump_transport_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");
        assert_eq!(handled, 2);
        assert_eq!(ingested, 2);
    }

    #[test]
    fn session_transport_event_sender_should_fail_when_receiver_dropped() {
        let (source, sender) = create_session_transport_event_bus();
        drop(source);
        let error = sender
            .send(TransportControlEvent::Authenticated {
                host_id: "host-a".to_string(),
            })
            .expect_err("send should fail after receiver dropped");
        assert!(matches!(
            error,
            crate::error::AppError::Internal(message) if message.contains("send failed")
        ));
    }
}
