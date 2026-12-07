use super::*;
use psengine_ctrl::*;

struct FeatureEngine {
    context: ControlSessionContext,
    active: bool,
    next: u32,
}
impl ControlSessionEngine for FeatureEngine {
    fn control_context(&self) -> Option<ControlSessionContext> {
        self.active.then(|| self.context.clone())
    }
    fn execute(
        &mut self,
        command: ControlSessionCommand,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        Ok(match command {
            ControlSessionCommand::Start(request) => {
                self.active = true;
                ControlSessionExecutionResult::ControlReady {
                    host_id: request.launch_request.host_id,
                    at: "2026-12-04T00:00:00Z".into(),
                    message: "控制就绪".into(),
                    session_id: "ABCDEFGHIJKLMNOPQRSTUVWX".into(),
                    server_type: Some(2),
                    prohibited: false,
                    context: self.context.clone(),
                }
            }
            ControlSessionCommand::PollControlSignal => {
                self.next += 1;
                self.context.keyboard.submitted_counter = self.next;
                ControlSessionExecutionResult::ProtocolEvent {
                    host_id: "console".into(),
                    at: "2026-12-04T00:00:00Z".into(),
                    event: ControlEvent::KeyboardTextSubmitted { counter: self.next },
                    context: self.context.clone(),
                }
            }
            ControlSessionCommand::Disconnect => {
                self.active = false;
                ControlSessionExecutionResult::Disconnected {
                    host_id: Some("console".into()),
                    at: "2026-12-04T00:00:00Z".into(),
                    message: "断开".into(),
                }
            }
            _ => ControlSessionExecutionResult::Noop {
                host_id: None,
                at: "2026-12-04T00:00:00Z".into(),
                message: String::new(),
            },
        })
    }
}

#[test]
fn protocol_events_keep_readiness_and_bounded_history_until_disconnect() {
    let engine = FeatureEngine {
        context: ControlProtocolState::new(
            app_core::RemotePlayProtocolProfile::Ps5V1,
            ControlSessionOptions::default(),
            Some(2),
            false,
        )
        .context()
        .clone(),
        active: false,
        next: 0,
    };
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(engine),
        Box::new(NoopRegistrationRecordSink),
    );
    service
        .configure_control(ControlSessionOptions::default())
        .unwrap();
    service.connect("console".into()).unwrap();
    service.send_control(ControlCommand::GoHome).unwrap();
    for _ in 0..70 {
        assert!(
            service
                .poll_control_signal()
                .unwrap()
                .snapshot
                .control_ready
        );
    }
    assert_eq!(service.control_event_revision(), 70);
    assert_eq!(
        service
            .control_context()
            .unwrap()
            .keyboard
            .submitted_counter,
        70
    );
    let events = service.drain_control_events();
    assert_eq!(events.len(), 64);
    assert_eq!(
        events[0].event,
        ControlEvent::KeyboardTextSubmitted { counter: 7 }
    );
    assert!(service.drain_control_events().is_empty());
    service.poll_control_signal().unwrap();
    service.disconnect();
    assert!(service.control_context().is_none());
    assert!(service.drain_control_events().is_empty());
}
