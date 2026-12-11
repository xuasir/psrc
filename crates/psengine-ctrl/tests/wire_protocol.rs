use app_core::{HostPlatform, RemotePlayProtocolProfile as Profile};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_ctrl::*;
fn decode(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
        .collect()
}
fn profile(value: &str) -> Profile {
    match value {
        "ps4V8" => Profile::Ps4V8,
        "ps4V9" => Profile::Ps4V9,
        "ps4V10" => Profile::Ps4V10,
        _ => Profile::Ps5V1,
    }
}
fn handshake(profile: Profile) -> ControlHandshake {
    build_control_handshake(ControlHandshakeInput {
        host: "127.0.0.1",
        port: 9295,
        profile,
        regist_key: "0123456789abcdef",
        morning: "000306090c0f1215181b1e2124272a2d",
        nonce: std::array::from_fn(|i| i as u8),
        device_id: std::array::from_fn(|i| i as u8),
        streaming_type: 1,
    })
    .unwrap()
}
#[test]
fn control_http_fields_and_counter_sequence_match_reference_vectors() {
    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
        "../../psengine-crypto/tests/vectors/session.json"
    ))
    .unwrap();
    for vector in fixtures["vectors"].as_array().unwrap() {
        let profile = profile(vector["profile"].as_str().unwrap());
        let built = build_control_handshake(ControlHandshakeInput {
            host: "127.0.0.1",
            port: 9295,
            profile,
            regist_key: "0123456789abcdef",
            morning: vector["morning"].as_str().unwrap(),
            nonce: decode(vector["nonce"].as_str().unwrap())
                .try_into()
                .unwrap(),
            device_id: std::array::from_fn(|i| i as u8),
            streaming_type: 1,
        })
        .unwrap();
        for (field, fixture) in [("RP-Auth", "auth"), ("RP-Did", "did"), ("RP-OSType", "os")] {
            let encoded = built
                .header
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{field}: ")))
                .unwrap();
            assert_eq!(
                STANDARD.decode(encoded).unwrap(),
                decode(vector[fixture].as_str().unwrap())
            );
        }
        let local_counter = match profile {
            Profile::Ps4V8 | Profile::Ps4V9 => 3,
            Profile::Ps4V10 => 4,
            Profile::Ps5V1 => 5,
        };
        assert_eq!(
            built
                .header
                .lines()
                .any(|line| line.starts_with("RP-PadProcNo:")),
            profile == Profile::Ps5V1
        );
        if profile == Profile::Ps5V1 {
            assert!(built
                .header
                .contains("RP-ConPath: 1\r\nRP-PadProcNo: 3\r\nRP-StartBitrate: "));
        }
        assert_eq!(built.codec.counters(), (local_counter, 0));
    }
}
#[test]
fn fragmented_frames_are_bounded_and_empty_payloads_keep_counters() {
    let mut codec = handshake(Profile::Ps5V1).codec;
    let before = codec.counters();
    let frame = codec.encode(0x1fe, &[]).unwrap();
    assert_eq!(codec.counters(), before);
    assert_eq!(frame, [0, 0, 0, 0, 1, 0xfe, 0, 0]);
    let mut decoder = ControlFrameDecoder::default();
    decoder.push(&frame[..3]).unwrap();
    assert!(decoder.next_frame().unwrap().is_none());
    decoder.push(&frame[3..]).unwrap();
    assert_eq!(decoder.next_frame().unwrap().unwrap().kind, 0x1fe);
    assert!(!decoder.has_partial_frame());
    assert!(codec
        .encode(1, &vec![0; CONTROL_FRAME_MAX_PAYLOAD + 1])
        .is_err());
    decoder.push(&[0, 1, 0, 1, 0, 1, 0, 0]).unwrap();
    assert!(decoder.next_frame().is_err());
    let mut decoder = ControlFrameDecoder::default();
    decoder.push(&[0, 0, 0, 0, 0, 1, 0, 1]).unwrap();
    assert!(decoder.next_frame().is_err());
}
#[test]
fn session_input_and_response_boundaries_are_strict() {
    for (host, key, version) in [
        ("127.0.0.1\r\nInjected: value", "0123", "1.0"),
        ("127.0.0.1", "01zz", "1.0"),
        ("127.0.0.1", "0123", "1.0\r\nInjected: value"),
    ] {
        assert!(build_session_request(&SessionRequestBuildInput {
            host: host.into(),
            port: 9295,
            platform: HostPlatform::Ps5,
            rp_regist_key: key.into(),
            rp_version: version.into()
        })
        .is_err());
    }
    let built = build_session_request(&SessionRequestBuildInput {
        host: "::1".into(),
        port: 9295,
        platform: HostPlatform::Ps5,
        rp_regist_key: "01230045".into(),
        rp_version: "1.0".into(),
    })
    .unwrap();
    assert!(built.request_header_text.contains("Host: [::1]:9295\r\n"));
    assert!(built.request_header_text.contains("RP-Registkey: 0123\r\n"));
    for header in [
        "HTTP/2 200 OK\r\n\r\n",
        "HTTP/1.1 20 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nRP-Nonce: x\r\nrp-nonce: y\r\n\r\n",
        "HTTP/1.1 200 OK\r\nRP-Nonce: x\n",
        "HTTP/1.1 200 OK\r\nInvalid Header: value\r\n\r\n",
    ] {
        assert!(parse_session_response_envelope_from_header_text(header).is_err());
    }
    for nonce in [
        "AAECAwQFBgcICQoLDA0ODx==",
        "AAECAwQF=gcICQoLDA0ODw==",
        "AAECAwQFBgcICQoLDA0ODw",
        "AA==",
    ] {
        let envelope = parse_session_response_envelope_from_header_text(&format!(
            "HTTP/1.1 200 OK\r\nRP-Nonce: {nonce}\r\n\r\n"
        ))
        .unwrap();
        assert!(matches!(
            evaluate_session_response("1.0", envelope),
            SessionRequestResult::NonceInvalid { .. }
        ));
    }
    let envelope = parse_session_response_envelope_from_header_text(
        "HTTP/1.1 403 Forbidden\r\nRP-Version: 9.0\r\nRP-Application-Reason: 0x80108b02\r\n\r\n",
    )
    .unwrap();
    assert!(matches!(
        evaluate_session_response("10.0", envelope),
        SessionRequestResult::ApplicationRejected { .. }
    ));
}
