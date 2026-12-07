use super::*;

#[test]
fn host_validating_adapter_should_reject_empty_host_id() {
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![]));
    let registration_error = adapter
        .validate_registration_target(" ")
        .expect_err("empty registration host id should fail");
    let connection_error = adapter
        .validate_connection_target(" ")
        .expect_err("empty connection host id should fail");

    assert!(matches!(
        registration_error,
        SessionError::InvalidOperation(message) if message.contains("registration host id is required")
    ));
    assert!(matches!(
        connection_error,
        SessionError::InvalidOperation(message) if message.contains("connection host id is required")
    ));
}

#[test]
fn host_validating_adapter_should_reject_missing_host() {
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![]));
    let error = adapter
        .validate_registration_target("missing-host")
        .expect_err("missing host should fail");
    assert!(matches!(error, SessionError::HostNotFound(host_id) if host_id == "missing-host"));
}

#[test]
fn host_validating_adapter_should_reject_manual_host_without_address_for_registration() {
    let manual = host_detail(
        "manual-no-address",
        app_core::HostKind::Manual,
        None,
        vec![app_core::HostCapability::Registration],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![manual]));
    let error = adapter
        .validate_registration_target("manual-no-address")
        .expect_err("manual host without address should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("manual host requires a valid address")
    ));
}

#[test]
fn host_validating_adapter_should_reject_already_registered_host() {
    let registered = host_detail(
        "registered-host",
        app_core::HostKind::Registered,
        Some("192.168.0.15"),
        vec![app_core::HostCapability::Registration],
        Some("2026-03-27T00:00:00Z"),
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![registered]));
    let error = adapter
        .validate_registration_target("registered-host")
        .expect_err("registered host should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("already registered")
    ));
}

#[test]
fn host_validating_adapter_should_reject_unregistrable_host() {
    let discovered = host_detail(
        "discovered-no-registration",
        app_core::HostKind::Discovered,
        Some("192.168.0.20"),
        vec![app_core::HostCapability::Streaming],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![discovered]));
    let error = adapter
        .validate_registration_target("discovered-no-registration")
        .expect_err("host without registration capability should fail");
    assert!(matches!(
        error,
        SessionError::InvalidOperation(message) if message.contains("does not support registration")
    ));
}

#[test]
fn host_validating_adapter_should_accept_registrable_host() {
    let discovered = host_detail(
        "discovered-registration",
        app_core::HostKind::Discovered,
        Some("192.168.0.21"),
        vec![app_core::HostCapability::Registration],
        None,
    );
    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![discovered]));
    adapter
        .validate_registration_target("discovered-registration")
        .expect("registrable host should pass");
}

#[test]
fn host_validating_adapter_should_enforce_connection_requirements() {
    let no_address = host_detail(
        "no-address",
        app_core::HostKind::Discovered,
        None,
        vec![app_core::HostCapability::Streaming],
        None,
    );
    let no_streaming = host_detail(
        "no-streaming",
        app_core::HostKind::Discovered,
        Some("10.0.0.2"),
        vec![app_core::HostCapability::Registration],
        None,
    );
    let connectable = host_detail(
        "connectable",
        app_core::HostKind::Registered,
        Some("10.0.0.3"),
        vec![app_core::HostCapability::Streaming],
        Some("2026-03-27T00:00:00Z"),
    );

    let adapter = HostValidatingSessionAdapter::new(TestHostResolver::with_hosts(vec![
        no_address,
        no_streaming,
        connectable,
    ]));

    let no_address_error = adapter
        .validate_connection_target("no-address")
        .expect_err("connection without address should fail");
    assert!(matches!(
        no_address_error,
        SessionError::InvalidOperation(message) if message.contains("requires a valid address")
    ));

    let no_streaming_error = adapter
        .validate_connection_target("no-streaming")
        .expect_err("connection without streaming capability should fail");
    assert!(matches!(
        no_streaming_error,
        SessionError::InvalidOperation(message) if message.contains("does not support streaming")
    ));

    adapter
        .validate_connection_target("connectable")
        .expect("connectable host should pass");
}
