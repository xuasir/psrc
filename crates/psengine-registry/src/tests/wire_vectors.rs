use crate::{
    RegistrationProtocolProfile, RegistrationTransport, RegistrationTransportRequest,
    TcpLanRegistrationTransport,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixtures {
    vectors: Vec<Vector>,
}
#[derive(Deserialize)]
struct Vector {
    profile: RegistrationProtocolProfile,
    payload: String,
    header: String,
}

fn decode(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn registration_http_headers_match_all_reference_vectors() {
    let fixtures: Fixtures = serde_json::from_str(include_str!(
        "../../../psengine-crypto/tests/vectors/registration.json"
    ))
    .unwrap();
    for vector in fixtures.vectors {
        let header = crate::transport::format_registration_header(
            vector.profile.request_path(),
            "127.0.0.1",
            vector.payload.len() / 2,
            vector.profile.rp_version(),
        );
        assert_eq!(
            header.as_bytes(),
            decode(&vector.header),
            "{:?}",
            vector.profile
        );
    }
}

#[test]
fn transport_rejects_injected_headers_before_opening_sockets() {
    let request = RegistrationTransportRequest {
        plan_id: "test".into(),
        host_id: "test".into(),
        host_address: "127.0.0.1".into(),
        request_path: RegistrationProtocolProfile::Ps5V1.request_path().into(),
        request_header: String::new(),
        encrypted_request_payload_bytes: vec![1],
        platform_metadata: crate::prepare::platform_metadata(RegistrationProtocolProfile::Ps5V1),
        registration_port: 9295,
        local_address: None,
    };
    for variant in 0..3 {
        let mut invalid = request.clone();
        match variant {
            0 => invalid.request_path.push_str("\r\nInjected: value"),
            1 => invalid.platform_metadata.rp_version = Some("1.0\r\nInjected: value".into()),
            _ => invalid.local_address = Some("127.0.0.1\r\nInjected: value".into()),
        }
        assert!(matches!(
            TcpLanRegistrationTransport::default().exchange(&invalid),
            Err(crate::RegistrationProtocolError::InvalidInput(_))
        ));
    }
}

#[test]
fn unicode_hex_is_rejected_and_response_debug_redacts_values() {
    let envelope = crate::parse_response_envelope_from_header_text("HTTP/1.1 200 OK\r\nPS5-RegistKey: 0é0\r\nRP-Key: 00112233445566778899aabbccddeeff\r\nPS5-Mac: aabbccddeeff\r\n\r\n").unwrap();
    assert!(
        crate::parse_lan_response_artifact("host", app_core::HostPlatform::Ps5, &envelope).is_err()
    );
    let debug = format!("{envelope:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("00112233445566778899aabbccddeeff"));
}
