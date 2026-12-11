use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_remote::signaling::*;
use serde_json::{json, Value};
fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/signaling.json")).unwrap()
}
#[test]
fn four_reference_session_messages_and_registration_data_match() {
    let vectors = vectors();
    for case in vectors["cases"].as_array().unwrap() {
        let body = case["body"].as_str().unwrap();
        let payload = format!("ver=1.0, type=text, body={body}");
        let message = SessionMessage::parse(&payload).unwrap();
        let encoded = message.payload().unwrap();
        assert_eq!(encoded.as_str(), payload);
        let decoded = SessionMessage::parse(&encoded).unwrap();
        assert_eq!(decoded, message);
    }
    let data = decode_registration_data(vectors["customData1"].as_str().unwrap()).unwrap();
    let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, vectors["customDecoded"]);
}

#[test]
fn port_exchange_accepts_optional_peer_and_unpadded_identity_fields() {
    let mut offer: Value =
        serde_json::from_str(vectors()["cases"][0]["body"].as_str().unwrap()).unwrap();
    let connection = offer["connRequest"].as_object_mut().unwrap();
    connection.remove("localPeerAddr");
    connection.insert("skey".into(), json!("AAECAwQFBgcICQoLDA0ODw"));
    connection.insert("localHashedId".into(), json!("AAECAwQFBgcICQoLDA0ODxAREhM"));
    let wire = |v: &Value| format!("ver=1.0, type=text, body={v}");
    let parsed = SessionMessage::parse(&wire(&offer))
        .unwrap()
        .connection
        .unwrap();
    assert_eq!(*parsed.key, std::array::from_fn(|i| i as u8));
    assert_eq!(*parsed.hashed_id, std::array::from_fn(|i| i as u8));
    assert!(parsed.peer.is_none());
    offer["connRequest"]["localPeerAddr"] = json!({"platform":"PROSPERO"});
    assert!(SessionMessage::parse(&wire(&offer)).is_err());
}
#[test]
fn peculiar_peer_field_is_repaired_without_modifying_escaped_strings() {
    let body = vectors()["cases"][0]["body"].as_str().unwrap().to_string();
    let malformed = body.replace(
        "\"localPeerAddr\":{\"accountId\":\"123456789\",\"platform\":\"REMOTE_PLAY\"},",
        "\"localPeerAddr\":,",
    );
    let parsed = SessionMessage::parse(&format!("ver=1.0, type=text, body={malformed}")).unwrap();
    assert!(parsed.connection.unwrap().peer.is_none());
    let mut value: Value = serde_json::from_str(&body).unwrap();
    value["extension"] = json!("a \"localPeerAddr\":, inside a string");
    assert!(SessionMessage::parse(&format!("ver=1.0, type=text, body={value}")).is_ok());
    for (field, bad) in [
        ("skey", json!(STANDARD.encode([1; 15]))),
        ("localHashedId", json!(STANDARD.encode([1; 19]))),
        ("sid", json!(65536)),
        ("candidate", json!([])),
        ("defaultRouteMacAddr", json!("aa:bb")),
    ] {
        let mut broken = value.clone();
        broken["connRequest"][field] = bad;
        assert!(SessionMessage::parse(&format!("ver=1.0, type=text, body={broken}")).is_err());
    }
    let mut broken = value;
    broken["reqId"] = json!(-1);
    assert!(SessionMessage::parse(&format!("ver=1.0, type=text, body={broken}")).is_err());
}

#[test]
fn reference_empty_skey_is_zero_filled_for_offer_and_accept() {
    // example 的 Base64 解码接受空 skey，calloc 保持其 16 字节全零。
    for action in ["OFFER", "ACCEPT"] {
        let mut body: Value =
            serde_json::from_str(vectors()["cases"][0]["body"].as_str().unwrap()).unwrap();
        body["action"] = json!(action);
        body["connRequest"]["skey"] = json!("");
        let message = SessionMessage::parse(&format!("ver=1.0, type=text, body={body}")).unwrap();
        assert_eq!(&*message.connection.as_ref().unwrap().key, &[0; 16]);
        assert_eq!(
            SessionMessage::parse(&message.payload().unwrap()).unwrap(),
            message
        );
    }
}
#[test]
fn notification_scopes_and_app_psn_identity_are_preserved_and_secrets_redacted() {
    let identity = app_psn::Identity {
        account_id: app_psn::account_id("123456789").unwrap(),
        online_id: "player".into(),
    };
    let credentials = PsnCredentials::from_identity(&identity, "test-token".into()).unwrap();
    assert_eq!(credentials.account_id, 123456789);
    assert!(!format!("{credentials:?}").contains("test-token"));
    let notice = json!({"dataType":"psn:sessionManager:sys:rps:customData1:updated","sessionId":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","to":{"accountId":"123456789"},"body":{"data":{"customData1":vectors()["customData1"]}}});
    let parsed = Notice::parse(notice.to_string().as_bytes()).unwrap();
    assert_eq!(parsed.account_id, Some(123456789));
    assert!(matches!(parsed.kind, NoticeKind::RegistrationData(_)));
    assert!(format!("{parsed:?}").contains("REDACTED"));
    for n in [15, 21] {
        assert!(decode_registration_data(&STANDARD.encode(STANDARD.encode(vec![1; n]))).is_err());
    }
    for n in [16, 17, 18, 19, 20] {
        assert_eq!(
            &*decode_registration_data(&STANDARD.encode(STANDARD.encode(vec![1; n]))).unwrap(),
            &[1; 16]
        );
    }
}

#[test]
fn real_psn_48_hex_client_duid_member_notifications_parse_and_reject_malformed_ids() {
    let client_duid = "0000000700410080341d63c6deb8cc3428013f4311a9440E";
    let created = json!({
        "version": "2.1",
        "method": 3001,
        "dataType": "psn:sessionManager:sys:rps:members:created",
        "to": { "accountId": 123456789u64, "onlineId": "player" },
        "body": {
            "data": {
                "sessionId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "members": [{
                    "accountId": "123456789",
                    "deviceUniqueId": client_duid,
                    "platform": "REMOTE_PLAY"
                }]
            }
        }
    });
    let parsed = Notice::parse(created.to_string().as_bytes()).unwrap();
    assert_eq!(
        parsed.session_id.as_deref(),
        Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
    );
    assert_eq!(parsed.account_id, Some(123456789));
    match parsed.kind {
        NoticeKind::MembersCreated(members) => {
            assert_eq!(members.len(), 1);
            assert_eq!(members[0].device_id, client_duid.to_ascii_lowercase());
            assert_eq!(members[0].platform.as_deref(), Some("REMOTE_PLAY"));
            assert_eq!(members[0].account_id, Some(123456789));
        }
        other => panic!("unexpected notice kind: {other:?}"),
    }
    for bad in [
        "",
        "short",
        "000000070041008",
        "gg".repeat(24).as_str(),
        "11".repeat(33).as_str(),
    ] {
        let invalid = json!({
            "dataType": "psn:sessionManager:sys:rps:members:created",
            "sessionId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "to": { "accountId": 123456789u64 },
            "body": { "data": { "members": [{ "deviceUniqueId": bad, "platform": "REMOTE_PLAY" }] } }
        });
        assert!(
            Notice::parse(invalid.to_string().as_bytes()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn expanded_candidate_list_roundtrips_with_count_and_byte_limits() {
    let body = vectors()["cases"][0]["body"].as_str().unwrap().to_string();
    let mut message = SessionMessage::parse(&format!("ver=1.0, type=text, body={body}")).unwrap();
    let template = message.connection.as_ref().unwrap().candidates[0].clone();
    message.connection.as_mut().unwrap().candidates = (0..MAX_CANDIDATES)
        .map(|index| {
            let mut candidate = template.clone();
            candidate.address.set_port(40000 + index as u16);
            candidate
        })
        .collect();
    let encoded = message.payload().unwrap();
    assert!(encoded.len() < MAX_MESSAGE);
    assert_eq!(SessionMessage::parse(&encoded).unwrap(), message);
    let mut broken: Value = serde_json::from_str(encoded.split_once("body=").unwrap().1).unwrap();
    let extra = broken["connRequest"]["candidate"][0].clone();
    broken["connRequest"]["candidate"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    assert!(SessionMessage::parse(&format!("ver=1.0, type=text, body={broken}")).is_err());
    message
        .connection
        .as_mut()
        .unwrap()
        .candidates
        .push(template);
    assert!(message.payload().is_err());
    assert!(SessionMessage::parse(&"x".repeat(MAX_MESSAGE + 1)).is_err());
}
