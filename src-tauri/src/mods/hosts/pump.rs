use crate::mods::hosts::{HostDiscoveryEvent, HostDiscoveryEventSource};

pub(crate) const HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK: usize = 32;

pub(crate) fn pump_host_discovery_events_from_source(
    source: &mut dyn HostDiscoveryEventSource,
    mut ingest: impl FnMut(HostDiscoveryEvent) -> crate::error::AppResult<()>,
) -> crate::error::AppResult<usize> {
    let mut handled = 0usize;
    loop {
        if handled >= HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK {
            break;
        }
        let next = source.poll_event().map_err(|error| {
            crate::error::AppError::Internal(format!("host discovery source poll failed: {error}"))
        })?;
        let Some(event) = next else {
            break;
        };
        ingest(event).map_err(|error| {
            crate::error::AppError::Internal(format!("host discovery event ingest failed: {error}"))
        })?;
        handled = handled.saturating_add(1);
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::{pump_host_discovery_events_from_source, HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK};
    use crate::mods::hosts::{
        create_host_discovery_event_bus, HostDiscoveryEvent, HostDiscoveryEventSource,
        NoopHostDiscoveryEventSource,
    };

    struct SequencedHostDiscoveryEventSource {
        events: Vec<crate::error::AppResult<Option<HostDiscoveryEvent>>>,
    }

    impl HostDiscoveryEventSource for SequencedHostDiscoveryEventSource {
        fn poll_event(&mut self) -> crate::error::AppResult<Option<HostDiscoveryEvent>> {
            if self.events.is_empty() {
                return Ok(None);
            }
            self.events.remove(0)
        }
    }

    fn event(host_id: &str) -> HostDiscoveryEvent {
        HostDiscoveryEvent::Snapshot {
            generation: 0,
            hosts: vec![app_core::DiscoveredHostDraft {
                protocol_data: app_core::HostDiscoveryProtocolData::default(),
                id: host_id.to_string(),
                name: format!("{host_id}-name"),
                address: "192.168.50.99".to_string(),
                platform: app_core::HostPlatform::Ps5,
                state: app_core::HostConnectionState::Ready,
                capabilities: vec![app_core::HostCapability::LocalNetwork],
                labels: vec!["scan".to_string()],
                note: None,
                seen_at: "2026-03-30T00:00:00Z".to_string(),
            }],
            scanned_at: Some("2026-03-30T00:00:00Z".to_string()),
        }
    }

    #[test]
    fn pump_host_discovery_events_once_should_return_zero_for_noop_source() {
        let mut source = NoopHostDiscoveryEventSource;
        let handled = pump_host_discovery_events_from_source(&mut source, |_event| Ok(()))
            .expect("pump should succeed");
        assert_eq!(handled, 0);
    }

    #[test]
    fn pump_host_discovery_events_once_should_process_two_events() {
        let mut source = SequencedHostDiscoveryEventSource {
            events: vec![
                Ok(Some(event("host-a"))),
                Ok(Some(event("host-b"))),
                Ok(None),
            ],
        };
        let mut ingested = 0usize;
        let handled = pump_host_discovery_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");
        assert_eq!(handled, 2);
        assert_eq!(ingested, 2);
    }

    #[test]
    fn pump_host_discovery_events_once_should_cap_handled_events_per_tick() {
        let mut events = Vec::new();
        for i in 0..(HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK + 2) {
            events.push(Ok(Some(event(&format!("host-{i}")))));
        }
        events.push(Ok(None));
        let mut source = SequencedHostDiscoveryEventSource { events };

        let mut ingested = 0usize;
        let handled = pump_host_discovery_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");
        assert_eq!(handled, HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK);
        assert_eq!(ingested, HOST_DISCOVERY_PUMP_MAX_EVENTS_PER_TICK);
    }

    #[test]
    fn pump_host_discovery_events_once_should_map_source_error_to_internal() {
        let mut source = SequencedHostDiscoveryEventSource {
            events: vec![Err(crate::error::AppError::InvalidParams(
                "boom".to_string(),
            ))],
        };
        let error = pump_host_discovery_events_from_source(&mut source, |_event| Ok(()))
            .expect_err("pump should fail");
        assert!(matches!(
            error,
            crate::error::AppError::Internal(message) if message.contains("source poll failed")
        ));
    }

    #[test]
    fn pump_host_discovery_events_once_should_consume_channel_source_events() {
        let (mut source, sender) = create_host_discovery_event_bus();
        sender
            .send(event("host-a"))
            .expect("first send should pass");
        sender
            .send(event("host-b"))
            .expect("second send should pass");

        let mut ingested = 0usize;
        let handled = pump_host_discovery_events_from_source(&mut source, |_event| {
            ingested = ingested.saturating_add(1);
            Ok(())
        })
        .expect("pump should succeed");
        assert_eq!(handled, 2);
        assert_eq!(ingested, 2);
    }
}
