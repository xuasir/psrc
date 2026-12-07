use super::*;

#[test]
fn discovery_to_registration_should_persist_back_into_host_repository() {
    let repository: Arc<dyn app_hosts::HostRepository> =
        Arc::new(app_hosts::InMemoryHostRepository::seeded());
    repository
        .upsert_discovered_hosts(vec![app_core::DiscoveredHostDraft {
            protocol_data: app_core::HostDiscoveryProtocolData::default(),
            id: "ps5-new-discovered".to_string(),
            name: "PS5 New Discovered".to_string(),
            address: "192.168.50.66".to_string(),
            platform: app_core::HostPlatform::Ps5,
            state: app_core::HostConnectionState::Ready,
            capabilities: vec![
                app_core::HostCapability::LocalNetwork,
                app_core::HostCapability::Registration,
            ],
            labels: vec![
                "lan".to_string(),
                "ddp".to_string(),
                "proto:00030010".to_string(),
                "confidence:90".to_string(),
            ],
            note: Some("discovered by integration test".to_string()),
            seen_at: "2026-03-30T12:30:00Z".to_string(),
        }])
        .expect("discovered host should be inserted");

    let adapter = HostValidatingSessionAdapter::new(RepositoryBackedTestResolver {
        repository: Arc::clone(&repository),
    });
    let mut service = SessionService::new_with_dependencies(
        adapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::simulated()),
        Box::new(RepositoryBackedTestSink {
            repository: Arc::clone(&repository),
        }),
    );

    service
        .start_registration_with_input("ps5-new-discovered".to_string(), preparation_input())
        .expect("start registration should pass");
    service
        .submit_registration_pin("00123456".to_string())
        .expect("pin should pass");
    service
        .submit_registration_credentials("AQIDBAUGBwg=".to_string())
        .expect("credentials should pass");
    let finalized = service
        .finalize_registration()
        .expect("finalize registration should pass");
    assert_eq!(
        finalized.snapshot.registration.phase,
        app_core::RegistrationPhase::Completed
    );

    let updated = repository
        .get_host_by_id("ps5-new-discovered")
        .expect("host should exist after finalize");
    assert_eq!(updated.kind, app_core::HostKind::Registered);
    assert!(updated.registration_record.is_some());
    assert!(updated
        .capabilities
        .iter()
        .any(|cap| cap == &app_core::HostCapability::Streaming));
}
