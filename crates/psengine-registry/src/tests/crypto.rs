use super::*;

#[test]
fn placeholder_crypto_provider_should_encrypt_payload() {
    let provider = crate::PlaceholderRegistrationCryptoProvider;
    let output = provider
        .encrypt_prepare(&crate::LanPrepareCryptoInput {
            profile: crate::RegistrationProtocolProfile::Ps5V1,
            pin: crate::PairingPin::parse("00123456").unwrap(),
            plan_id: "plan-x".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            inner_header: "Client-Type: Windows\r\n".to_string(),
            payload_bytes: b"hello-registration".to_vec(),
            counter: 1,
        })
        .expect("provider should succeed");

    assert_eq!(output.metadata.scheme, "psengine-reg-frame-v1");
    assert_eq!(output.metadata.counter, 1);
    assert_eq!(output.metadata.nonce_hex.len(), 24);
    assert_eq!(output.metadata.tag_hex.len(), 32);
    assert_ne!(output.encrypted_payload_bytes, b"hello-registration");

    let decrypted = provider
        .decrypt_finalize(&crate::LanFinalizeCryptoInput {
            plan_id: "plan-x".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            encrypted_payload_bytes: output.encrypted_payload_bytes.clone(),
            expected_counter: 1,
        })
        .expect("decrypt should succeed");
    assert_eq!(decrypted.decrypted_payload_bytes, b"hello-registration");
}

#[test]
fn placeholder_crypto_provider_should_reject_invalid_input() {
    let provider = crate::PlaceholderRegistrationCryptoProvider;
    let err = provider
        .encrypt_prepare(&crate::LanPrepareCryptoInput {
            profile: crate::RegistrationProtocolProfile::Ps5V1,
            pin: crate::PairingPin::parse("00123456").unwrap(),
            plan_id: "plan-x".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            inner_header: " ".to_string(),
            payload_bytes: b"hello-registration".to_vec(),
            counter: 0,
        })
        .expect_err("invalid input should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}

#[test]
fn build_lan_prepare_should_use_crypto_provider_output() {
    let prepared = crate::build_lan_prepare_with_provider(
        &draft(),
        "plan-unit-test",
        &crate::PairingPin::parse("00123456").unwrap(),
        &FixedCryptoProvider,
    )
    .expect("prepare should succeed");

    assert_eq!(prepared.encrypted_payload_bytes, vec![1, 2, 3, 4]);
    assert_eq!(prepared.encryption_placeholder.scheme, "test-provider");
    assert_eq!(prepared.encryption_placeholder.counter, 99);
    assert_eq!(
        prepared.encryption_placeholder.nonce_hex,
        "00112233445566778899aabb"
    );
    assert_eq!(
        prepared.encryption_placeholder.tag_hex,
        "00112233445566778899aabbccddeeff"
    );
}

#[test]
fn decrypt_finalize_should_fail_on_invalid_magic() {
    let provider = crate::PlaceholderRegistrationCryptoProvider;
    let mut encrypted = provider
        .encrypt_prepare(&crate::LanPrepareCryptoInput {
            profile: crate::RegistrationProtocolProfile::Ps5V1,
            pin: crate::PairingPin::parse("00123456").unwrap(),
            plan_id: "plan-x".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            inner_header: "Client-Type: Windows\r\n".to_string(),
            payload_bytes: b"hello-registration".to_vec(),
            counter: 1,
        })
        .expect("encrypt should pass")
        .encrypted_payload_bytes;
    encrypted[0] = b'X';

    let err = provider
        .decrypt_finalize(&crate::LanFinalizeCryptoInput {
            plan_id: "plan-x".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            encrypted_payload_bytes: encrypted,
            expected_counter: 1,
        })
        .expect_err("invalid magic should fail");
    assert!(err
        .to_string()
        .contains("invalid registration crypto frame magic"));
}

#[test]
fn decrypt_finalize_should_fail_on_truncated_frame() {
    let provider = crate::PlaceholderRegistrationCryptoProvider;
    let encrypted = provider
        .encrypt_prepare(&crate::LanPrepareCryptoInput {
            profile: crate::RegistrationProtocolProfile::Ps5V1,
            pin: crate::PairingPin::parse("00123456").unwrap(),
            plan_id: "plan-trunc".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            inner_header: "Client-Type: Windows\r\n".to_string(),
            payload_bytes: b"hello-registration".to_vec(),
            counter: 1,
        })
        .expect("encrypt should pass");
    let mut truncated = encrypted.encrypted_payload_bytes;
    truncated.truncate(truncated.len() - 5);
    let err = provider
        .decrypt_finalize(&crate::LanFinalizeCryptoInput {
            plan_id: "plan-trunc".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            encrypted_payload_bytes: truncated,
            expected_counter: 1,
        })
        .expect_err("truncated frame should fail");
    assert!(err.to_string().contains("truncated"));
}

#[test]
fn decrypt_finalize_should_fail_on_tag_mismatch() {
    let provider = crate::PlaceholderRegistrationCryptoProvider;
    let mut encrypted = provider
        .encrypt_prepare(&crate::LanPrepareCryptoInput {
            profile: crate::RegistrationProtocolProfile::Ps5V1,
            pin: crate::PairingPin::parse("00123456").unwrap(),
            plan_id: "plan-tag".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            inner_header: "Client-Type: Windows\r\n".to_string(),
            payload_bytes: b"hello-registration".to_vec(),
            counter: 1,
        })
        .expect("encrypt should pass")
        .encrypted_payload_bytes;
    let last = encrypted.len() - 1;
    encrypted[last] ^= 0x7f;

    let err = provider
        .decrypt_finalize(&crate::LanFinalizeCryptoInput {
            plan_id: "plan-tag".to_string(),
            request_path: "/sie/ps5/rp/sess/rgst".to_string(),
            encrypted_payload_bytes: encrypted,
            expected_counter: 1,
        })
        .expect_err("tag mismatch should fail");
    assert!(err.to_string().contains("tag mismatch"));
}

#[test]
fn stateful_engine_finalize_should_fail_when_decrypted_header_invalid() {
    let engine = crate::StatefulRegistrationEngine::simulated_with_crypto_provider(Box::new(
        InvalidHeaderCryptoProvider,
    ));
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
        .expect_err("invalid decrypted header should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidResponse(_)
    ));
}
