use app_core::{Clock, ClockRef};
use app_session::{NoopRegistrationRecordSink, SessionService, StubSessionAdapter};
use std::sync::{Arc, Mutex};

struct TestClock(Mutex<String>);
impl Clock for TestClock {
    fn now_rfc3339(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

#[test]
fn session_snapshots_use_the_injected_clock() {
    let clock = Arc::new(TestClock(Mutex::new("2026-12-04T01:02:03Z".to_string())));
    let shared_clock: ClockRef = clock.clone();
    let mut service = SessionService::new_with_clock(
        StubSessionAdapter,
        Box::new(
            psengine_registry::StatefulRegistrationEngine::simulated()
                .with_clock(shared_clock.clone()),
        ),
        Box::new(
            psengine_ctrl::StatefulControlSessionEngine::simulated()
                .with_clock(shared_clock.clone()),
        ),
        Box::new(NoopRegistrationRecordSink),
        shared_clock,
    );
    assert_eq!(service.snapshot().updated_at, "2026-12-04T01:02:03Z");
    *clock.0.lock().unwrap() = "2026-12-04T04:05:06Z".to_string();
    assert_eq!(
        service
            .select_host(Some("host".to_string()))
            .snapshot
            .updated_at,
        "2026-12-04T04:05:06Z"
    );
    let registered = service
        .start_registration_with_input(
            "host".to_string(),
            psengine_registry::HostPreparationInput {
                profile: Some(psengine_registry::RegistrationProtocolProfile::Ps5V1),
                confirmations: psengine_registry::HostPreparationConfirmations {
                    remote_play_enabled: true,
                    account_matches: true,
                    pairing_screen_open: true,
                    console_ready: true,
                },
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        registered.snapshot.registration.updated_at,
        "2026-12-04T04:05:06Z"
    );
}
