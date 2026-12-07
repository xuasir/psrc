use psengine_remote::{
    holepunch::{stun::*, *},
    RemoteError,
};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
fn bytes(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
#[test]
fn reference_stun_and_probe_vectors() {
    let fixture: Value = serde_json::from_str(include_str!("vectors/holepunch.json")).unwrap();
    for case in fixture["stun"].as_array().unwrap() {
        let request = bytes(&case["request"]);
        let transaction = request[8..20].try_into().unwrap();
        assert_eq!(binding_request(transaction).to_vec(), request);
        let mapped = binding_response(&bytes(&case["response"]), transaction).unwrap();
        assert_eq!(
            mapped.ip(),
            case["address"].as_str().unwrap().parse::<IpAddr>().unwrap()
        );
        assert_eq!(mapped.port(), case["port"].as_u64().unwrap() as u16);
    }
    for case in fixture["probe"].as_array().unwrap() {
        let input = bytes(&case["request"]);
        let packet = ProbePacket::parse(&input).unwrap();
        assert_eq!(packet.encode().to_vec(), input);
        let source = SocketAddr::new(
            case["source"].as_str().unwrap().parse().unwrap(),
            case["port"].as_u64().unwrap() as u16,
        );
        let response = packet.response(source).unwrap();
        assert_eq!(response.encode().to_vec(), bytes(&case["response"]));
        assert!(response.matches(&packet.sender, &packet.peer));
        if source.is_ipv4() {
            assert_eq!(response.observed_ipv4(), Some(source));
        }
    }
}
#[test]
fn stun_padding_identity_and_conflict_boundaries() {
    let fixture: Value = serde_json::from_str(include_str!("vectors/holepunch.json")).unwrap();
    let mut response = bytes(&fixture["stun"][1]["response"]);
    let transaction = response[8..20].try_into().unwrap();
    response.splice(20..20, [0x80, 0x22, 0, 1, b'x', 0, 0, 0]);
    response[3] = 20;
    assert!(binding_response(&response, transaction).is_ok());
    let mut conflict = response.clone();
    conflict.extend_from_slice(&response[28..]);
    conflict[3] = 32;
    *conflict.last_mut().unwrap() ^= 1;
    assert!(binding_response(&conflict, transaction).is_err());
    response[27] = 0xff;
    assert!(binding_response(&response, transaction).is_ok()); // padding为保留字节
    response[23] = 9;
    assert!(binding_response(&response, transaction).is_err());
    let response = bytes(&fixture["stun"][0]["response"]);
    assert!(binding_response(&response, [0; 12]).is_err());
    for size in 0..response.len() {
        assert!(binding_response(&response[..size], transaction).is_err());
    }
    let mut probe = bytes(&fixture["probe"][0]["request"]);
    probe[0] = 9;
    assert!(ProbePacket::parse(&probe).is_err());
    assert!(matches!(
        ProbePacket::parse(&probe[..87]),
        Err(RemoteError::Invalid(_))
    ));
}
#[test]
fn allocation_confidence_missing_servers_and_prediction_budget() {
    let sample = |ordinal, port| MappingSample {
        ordinal,
        server: format!("127.0.0.1:{}", ordinal + 1).parse().unwrap(),
        mapped: format!("203.0.113.2:{port}").parse().unwrap(),
    };
    assert_eq!(allocation(&[sample(0, 10000)]), PortAllocation::Unknown);
    assert_eq!(
        allocation(&[sample(0, 10000), sample(1, 10000)]),
        PortAllocation::Stable
    );
    assert_eq!(
        allocation(&[sample(0, 10000), sample(1, 10003), sample(3, 10009)]),
        PortAllocation::Incremental(3)
    );
    assert_eq!(
        allocation(&[sample(0, 10000), sample(1, 10003), sample(2, 10008)]),
        PortAllocation::Random
    );
    assert_eq!(
        allocation(&[sample(0, 10000), sample(1, 50000), sample(2, 50001)]),
        PortAllocation::Unknown
    );
    assert_eq!(
        predicted_ports(
            "203.0.113.2:65530".parse().unwrap(),
            PortAllocation::Incremental(3),
            99
        )
        .len(),
        1
    );
    assert!(predicted_ports(
        "203.0.113.2:1024".parse().unwrap(),
        PortAllocation::Incremental(-1),
        8
    )
    .is_empty());
}
