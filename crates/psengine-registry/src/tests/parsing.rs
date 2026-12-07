#[test]
fn parse_lan_response_artifact_should_extract_required_headers() {
    let artifact = crate::parse_lan_response_artifact(
        "host-z",
        app_core::HostPlatform::Ps5,
        &crate::RegistrationResponseEnvelope {
            status_code: 200,
            headers: vec![
                crate::RegistrationHeader {
                    key: "PS5-RegistKey".to_string(),
                    value: "00112233".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-KeyType".to_string(),
                    value: "7".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-Key".to_string(),
                    value: "445566778899aabbccddeeff00112233".to_string(),
                },
                crate::RegistrationHeader {
                    key: "PS5-Mac".to_string(),
                    value: "aabbccddeeff".to_string(),
                },
                crate::RegistrationHeader {
                    key: "PS5-Nickname".to_string(),
                    value: "Living Room PS5".to_string(),
                },
            ],
        },
    )
    .expect("parse should succeed");

    assert_eq!(artifact.host_id, "host-z");
    assert_eq!(artifact.rp_regist_key, "00112233");
    assert_eq!(artifact.rp_key, "445566778899aabbccddeeff00112233");
    assert_eq!(artifact.rp_key_type, 7);
    assert_eq!(artifact.server_mac, "aabbccddeeff");
    assert_eq!(artifact.server_nickname.as_deref(), Some("Living Room PS5"));
}

#[test]
fn parse_lan_response_artifact_should_fail_when_required_headers_missing() {
    let err = crate::parse_lan_response_artifact(
        "host-z",
        app_core::HostPlatform::Ps5,
        &crate::RegistrationResponseEnvelope {
            status_code: 200,
            headers: vec![crate::RegistrationHeader {
                key: "RP-KeyType".to_string(),
                value: "7".to_string(),
            }],
        },
    )
    .expect_err("missing headers should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}

#[test]
fn parse_lan_response_artifact_should_fail_on_invalid_hex() {
    let err = crate::parse_lan_response_artifact(
        "host-z",
        app_core::HostPlatform::Ps5,
        &crate::RegistrationResponseEnvelope {
            status_code: 200,
            headers: vec![
                crate::RegistrationHeader {
                    key: "PS5-RegistKey".to_string(),
                    value: "0011zz33".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-KeyType".to_string(),
                    value: "7".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-Key".to_string(),
                    value: "445566778899aabbccddeeff00112233".to_string(),
                },
                crate::RegistrationHeader {
                    key: "PS5-Mac".to_string(),
                    value: "aabbccddeeff".to_string(),
                },
            ],
        },
    )
    .expect_err("invalid hex should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}

#[test]
fn parse_lan_response_artifact_should_fail_on_invalid_length() {
    let err = crate::parse_lan_response_artifact(
        "host-z",
        app_core::HostPlatform::Ps5,
        &crate::RegistrationResponseEnvelope {
            status_code: 200,
            headers: vec![
                crate::RegistrationHeader {
                    key: "PS5-RegistKey".to_string(),
                    value: "00112233".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-KeyType".to_string(),
                    value: "7".to_string(),
                },
                crate::RegistrationHeader {
                    key: "RP-Key".to_string(),
                    value: "44556677".to_string(),
                },
                crate::RegistrationHeader {
                    key: "PS5-Mac".to_string(),
                    value: "aabbcc".to_string(),
                },
            ],
        },
    )
    .expect_err("invalid length should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}

#[test]
fn parse_response_envelope_from_header_text_should_succeed() {
    let text = "HTTP/1.1 200 OK\r\nPS5-RegistKey: 00112233\r\nRP-KeyType: 7\r\nRP-Key: 445566778899aabbccddeeff00112233\r\nPS5-Mac: aabbccddeeff\r\n\r\n";
    let envelope =
        crate::parse_response_envelope_from_header_text(text).expect("parse should succeed");
    assert_eq!(envelope.status_code, 200);
    assert_eq!(envelope.headers.len(), 4);
    assert_eq!(envelope.headers[0].key, "PS5-RegistKey");
    assert_eq!(envelope.headers[0].value, "00112233");
}

#[test]
fn parse_response_envelope_from_header_text_should_fail_on_invalid_status() {
    let err = crate::parse_response_envelope_from_header_text(
        "HTTP/1.1 ???\r\nPS5-RegistKey: 00112233\r\n\r\n",
    )
    .expect_err("parse should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}

#[test]
fn parse_response_envelope_from_header_text_should_fail_on_invalid_header_line() {
    let err = crate::parse_response_envelope_from_header_text(
        "HTTP/1.1 200 OK\r\nPS5-RegistKey 00112233\r\n\r\n",
    )
    .expect_err("parse should fail");
    assert!(matches!(
        err,
        crate::RegistrationProtocolError::InvalidInput(_)
    ));
}
