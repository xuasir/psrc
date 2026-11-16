use crate::{
    parse_ddp_response_envelope, parse_ddp_response_payload, HostDiscoveryScanner,
    StubAlternatingHostDiscoveryScanner,
};
use std::net::IpAddr;
use std::str::FromStr;

fn parse_confidence(host: &app_core::DiscoveredHostDraft) -> u8 {
    host.labels
        .iter()
        .find_map(|label| label.strip_prefix("confidence:"))
        .and_then(|value| value.parse::<u8>().ok())
        .expect("confidence label should be present and valid")
}

#[test]
fn parse_ddp_response_payload_should_parse_required_headers() {
    let payload = b"HTTP/1.1 200 OK\r\nhost-id: ps5-living-room\r\nhost-name: Living Room PS5\r\nhost-type: PS5\r\nhost-status: standby\r\ndevice-discovery-protocol-version:00030010\r\nrunning-app-name: Astro Bot\r\n\r\n";
    let host = parse_ddp_response_payload(payload, IpAddr::from_str("192.168.50.28").unwrap())
        .expect("payload should parse");

    assert_eq!(host.id, "ps5-living-room");
    assert_eq!(host.name, "Living Room PS5");
    assert_eq!(host.address, "192.168.50.28");
    assert_eq!(host.platform, app_core::HostPlatform::Ps5);
    assert_eq!(host.state, app_core::HostConnectionState::Ready);
    assert!(host.note.as_deref().unwrap_or("").contains("Astro Bot"));
    assert!(host.labels.iter().any(|label| label == "proto:00030010"));
    assert!(host
        .labels
        .iter()
        .any(|label| label.starts_with("confidence:")));
}

#[test]
fn parse_ddp_response_payload_should_support_alias_headers_matrix() {
    let payload = b"HTTP/1.1 200 OK\r\ndevice-id: ps4-office\r\ndevice-name: Office PS4\r\ndevice-type: PS4\r\nstate: connected\r\nprotocol-version:00030011\r\nsystem-version:11.00\r\n\r\n";
    let host = parse_ddp_response_payload(payload, IpAddr::from_str("10.0.0.20").unwrap())
        .expect("payload should parse with alias headers");

    assert_eq!(host.id, "ps4-office");
    assert_eq!(host.name, "Office PS4");
    assert_eq!(host.platform, app_core::HostPlatform::Ps4);
    assert_eq!(host.state, app_core::HostConnectionState::Connected);
    assert!(host.labels.iter().any(|label| label == "proto:00030011"));
    assert!(host.note.as_deref().unwrap_or("").contains("11.00"));
}

#[test]
fn parse_ddp_response_payload_should_fail_without_host_id() {
    let payload = b"HTTP/1.1 200 OK\r\nhost-name: Living Room PS5\r\n\r\n";
    let error = parse_ddp_response_payload(payload, IpAddr::from_str("192.168.50.28").unwrap())
        .expect_err("payload without host-id should fail");
    assert!(matches!(error, crate::HostDiscoveryError::Parse(_)));
}

#[test]
fn parse_ddp_response_payload_should_increase_confidence_with_richer_headers() {
    let minimal = b"HTTP/1.1 200 OK\r\nhost-id: host-a\r\n\r\n";
    let rich = b"HTTP/1.1 200 OK\r\nhost-id: host-a\r\nhost-name: Living Room PS5\r\nhost-type: PS5\r\nhost-status: standby\r\ndevice-discovery-protocol-version:00030010\r\nsystem-version:10.00\r\n\r\n";

    let minimal_host =
        parse_ddp_response_payload(minimal, IpAddr::from_str("192.168.0.10").unwrap())
            .expect("minimal payload should parse");
    let rich_host = parse_ddp_response_payload(rich, IpAddr::from_str("192.168.0.10").unwrap())
        .expect("rich payload should parse");

    let minimal_conf = parse_confidence(&minimal_host);
    let rich_conf = parse_confidence(&rich_host);
    assert!(rich_conf > minimal_conf);
}

#[test]
fn parse_ddp_response_envelope_should_capture_status_and_headers() {
    let payload = b"HTTP/1.1 200 OK\r\nhost-id: ps5-a\r\nhost-type: PS5\r\n\r\n";
    let envelope = parse_ddp_response_envelope(payload).expect("envelope should parse");
    assert_eq!(envelope.status_line.as_deref(), Some("HTTP/1.1 200 OK"));
    assert_eq!(
        envelope.headers.get("host-id").map(String::as_str),
        Some("ps5-a")
    );
    assert_eq!(
        envelope.headers.get("host-type").map(String::as_str),
        Some("PS5")
    );
}

#[test]
fn stub_alternating_scanner_should_alternate_result_count() {
    let scanner = StubAlternatingHostDiscoveryScanner;
    let first = scanner.scan(0).expect("scan 0 should pass");
    let second = scanner.scan(1).expect("scan 1 should pass");
    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 1);
}
