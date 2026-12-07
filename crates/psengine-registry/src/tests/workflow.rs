use super::*;

#[test]
fn stub_engine_prepare_should_collect_context() {
    let engine = StubRegistrationEngine;
    let RegistrationExecutionResult::Prepared(plan) = engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .unwrap()
    else {
        panic!("expected plan")
    };
    assert_eq!(plan.host_id, "host-a");
    assert_eq!(plan.lan_prepare.request_path, "/sie/ps5/rp/sess/rgst");
    assert_eq!(
        plan.lan_prepare.platform_metadata.rp_version.as_deref(),
        Some("1.0")
    );
    assert!(plan.lan_prepare.inner_header.is_empty());
    assert!(plan.lan_prepare.encrypted_payload_bytes.is_empty());
}

#[test]
fn stub_engine_prepare_should_reject_empty_address() {
    let mut input = draft();
    input.address = " ".into();
    assert!(matches!(
        StubRegistrationEngine.execute(RegistrationCommand::Prepare { draft: input }),
        Err(crate::RegistrationProtocolError::InvalidInput(_))
    ));
}

#[test]
fn prepare_should_use_explicit_legacy_profile() {
    let mut input = draft();
    input.platform = app_core::HostPlatform::Ps4;
    input.profile = crate::RegistrationProtocolProfile::Ps4V8;
    input.psn_account_id = None;
    input.psn_online_id = Some("legacy-online-id".into());
    input.account_kind = crate::RegistrationAccountKind::OnlineId;
    let prepared = crate::build_lan_prepare_with_provider(
        &input,
        "legacy-plan",
        &crate::PairingPin::parse("00123456").unwrap(),
        &crate::PlaceholderRegistrationCryptoProvider,
    )
    .unwrap();
    assert_eq!(prepared.request_path, "/sce/rp/regist");
    assert!(!prepared.request_header.contains("RP-Version:"));
    assert!(prepared
        .inner_header
        .contains("Np-Online-Id: legacy-online-id"));
}

#[test]
fn stateful_engine_should_follow_happy_path() {
    let engine = StatefulRegistrationEngine::simulated();
    let RegistrationExecutionResult::Prepared(plan) = engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .unwrap()
    else {
        panic!("expected plan")
    };
    assert!(plan.lan_prepare.payload_bytes.is_empty());
    assert!(plan.lan_prepare.encrypted_payload_bytes.is_empty());

    let pin = engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".to_string(),
        })
        .expect("submit pin should pass");
    match pin {
        RegistrationExecutionResult::Progressed(snapshot) => {
            assert_eq!(
                snapshot.phase,
                app_core::RegistrationPhase::SubmittingCredentials
            );
        }
        other => panic!("unexpected pin result: {other:?}"),
    }

    let credentials = engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "AQIDBAUGBwg=".to_string(),
        })
        .expect("submit credentials should pass");
    match credentials {
        RegistrationExecutionResult::Progressed(snapshot) => {
            assert_eq!(snapshot.phase, app_core::RegistrationPhase::Finalizing);
        }
        other => panic!("unexpected credentials result: {other:?}"),
    }

    let finalized = engine
        .execute(RegistrationCommand::Finalize)
        .expect("finalize should pass");
    match finalized {
        RegistrationExecutionResult::Completed(artifact) => {
            assert_eq!(artifact.host_id, "host-a");
            assert_eq!(artifact.rp_regist_key.len(), 32);
            assert_eq!(artifact.rp_key.len(), 32);
            assert_eq!(artifact.rp_key_type, 5);
            assert_eq!(artifact.server_mac.len(), 12);
        }
        other => panic!("unexpected finalize result: {other:?}"),
    }
}

#[test]
fn stateful_engine_finalize_should_use_transport_request_context() {
    let transport = RecordingTransport::default();
    let calls = Arc::clone(&transport.calls);
    let engine = StatefulRegistrationEngine::new_with_dependencies(
        Box::new(crate::PlaceholderRegistrationCryptoProvider),
        Box::new(transport),
    );
    engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .expect("prepare should pass");
    engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".to_string(),
        })
        .expect("pin should pass");
    engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "AQIDBAUGBwg=".to_string(),
        })
        .expect("credentials should pass");
    engine
        .execute(RegistrationCommand::Finalize)
        .expect("finalize should pass");
    let guard = calls.lock().expect("transport calls should be available");
    assert_eq!(guard.len(), 1);
    let request = &guard[0];
    assert_eq!(request.host_id, "host-a");
    assert_eq!(request.host_address, "192.168.1.2");
    assert!(request
        .request_header
        .contains("POST /sie/ps5/rp/sess/rgst"));
    assert!(!request.encrypted_request_payload_bytes.is_empty());
}

#[test]
fn stateful_engine_finalize_should_fail_when_transport_response_invalid() {
    let engine = StatefulRegistrationEngine::new_with_dependencies(
        Box::new(crate::PlaceholderRegistrationCryptoProvider),
        Box::new(EmptyResponseTransport),
    );
    engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .expect("prepare should pass");
    engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".to_string(),
        })
        .expect("pin should pass");
    engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "AQIDBAUGBwg=".to_string(),
        })
        .expect("credentials should pass");
    let err = engine
        .execute(RegistrationCommand::Finalize)
        .expect_err("invalid transport response should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidResponse(_)
    ));
}

#[test]
fn stateful_engine_finalize_should_fail_when_transport_status_not_success() {
    let engine = StatefulRegistrationEngine::new_with_dependencies(
        Box::new(crate::PlaceholderRegistrationCryptoProvider),
        Box::new(NonSuccessStatusTransport),
    );
    engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .expect("prepare should pass");
    engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".to_string(),
        })
        .expect("pin should pass");
    engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "AQIDBAUGBwg=".to_string(),
        })
        .expect("credentials should pass");
    let err = engine
        .execute(RegistrationCommand::Finalize)
        .expect_err("non-success status should fail");
    match err {
        crate::RegistrationProtocolError::TransportRejected {
            status_code,
            application_reason,
            message,
        } => {
            assert_eq!(status_code, 503);
            assert_eq!(application_reason.as_deref(), Some("0x80108b00"));
            assert!(message.contains("unexpected status"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn stateful_engine_should_reject_out_of_order_commands() {
    let engine = StatefulRegistrationEngine::simulated();
    let err = engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".to_string(),
        })
        .expect_err("submit pin before prepare should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidPhase(_)
    ));
}

#[test]
fn stateful_engine_should_allow_cancel_and_restart() {
    let engine = StatefulRegistrationEngine::simulated();
    engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .expect("prepare should pass");
    let cancelled = engine
        .execute(RegistrationCommand::Cancel)
        .expect("cancel should pass");
    match cancelled {
        RegistrationExecutionResult::Cancelled(snapshot) => {
            assert_eq!(snapshot.phase, app_core::RegistrationPhase::Cancelled);
        }
        other => panic!("unexpected cancel result: {other:?}"),
    }

    let second_prepare = engine
        .execute(RegistrationCommand::Prepare { draft: draft() })
        .expect("prepare should still work after cancel");
    assert!(matches!(
        second_prepare,
        RegistrationExecutionResult::Prepared(_)
    ));
}
