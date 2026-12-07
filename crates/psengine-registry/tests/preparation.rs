use app_core::*;
use psengine_registry::*;

fn host() -> HostDetail {
    HostDetail {
        id: "manual-1".into(),
        name: "我的主机".into(),
        address: Some("PS5.local".into()),
        kind: HostKind::Manual,
        platform: HostPlatform::Ps5,
        state: HostConnectionState::Offline,
        capabilities: vec![],
        labels: vec![],
        registered_at: None,
        registration_record: None,
        discovery: None,
        last_connected_at: None,
        last_seen_at: None,
        note: None,
    }
}

fn confirmed() -> HostPreparationInput {
    HostPreparationInput {
        profile: Some(RegistrationProtocolProfile::Ps5V1),
        confirmations: HostPreparationConfirmations {
            remote_play_enabled: true,
            account_matches: true,
            pairing_screen_open: true,
            console_ready: true,
        },
        ..Default::default()
    }
}

#[test]
fn modern_account_and_pairing_pin_have_strict_formats_and_redacted_debug() {
    let account = AccountId::parse(" AQIDBAUGBwg= ").unwrap();
    assert_eq!(account.as_bytes(), &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(account.to_base64(), "AQIDBAUGBwg=");
    for value in [
        "",
        "AQID",
        "QWNjb3VudElk",
        "AQIDBAUGBwg",
        "AQIDBAUGBwg-",
        "!!!!!!!!!!!!",
    ] {
        assert!(AccountId::parse(value).is_err());
    }
    assert_eq!(PairingPin::parse("00123456").unwrap().value(), 123456);
    for value in [
        "1234",
        "1234567",
        "123456789",
        "１２３４５６７８",
        "1234567 ",
        " 12345678",
    ] {
        assert!(PairingPin::parse(value).is_err());
    }
    assert_eq!(format!("{account:?}"), "AccountId([REDACTED])");
    assert_eq!(
        format!(
            "{:?}",
            RegistrationCommand::SubmitPin {
                pin: "00123456".into()
            }
        ),
        "SubmitPin([REDACTED])"
    );
    assert_eq!(
        format!(
            "{:?}",
            RegistrationCommand::SubmitCredentials {
                payload: "AQIDBAUGBwg=".into()
            }
        ),
        "SubmitCredentials([REDACTED])"
    );
}

#[test]
fn profiles_follow_firmware_boundaries() {
    use RegistrationProtocolProfile::*;
    for (platform, version, expected) in [
        (HostPlatform::Ps4, "1", Some(Ps4V8)),
        (HostPlatform::Ps4, "6999999", Some(Ps4V8)),
        (HostPlatform::Ps4, "7000000", Some(Ps4V9)),
        (HostPlatform::Ps4, "8000000", Some(Ps4V10)),
        (HostPlatform::Ps5, "8050000", None),
        (HostPlatform::Ps5, "8050001", Some(Ps5V1)),
        (HostPlatform::Unknown, "9000000", None),
        (HostPlatform::Ps4, "0", None),
        (HostPlatform::Ps4, "8.00", None),
    ] {
        assert_eq!(
            RegistrationProtocolProfile::from_system_version(&platform, version),
            expected
        );
    }
    assert_eq!(Ps5V1.rp_version(), Some("1.0"));
    assert_eq!(Ps4V9.request_path(), "/sce/rp/regist");
}

#[test]
fn manual_preparation_returns_actionable_requirements_and_preserves_identity() {
    let prepared = prepare_host(&host(), &HostPreparationInput::default()).unwrap();
    assert!(!prepared.ready);
    assert!(prepared
        .requirements
        .contains(&HostPreparationRequirement::SelectProtocolProfile));
    assert!(prepared
        .requirements
        .contains(&HostPreparationRequirement::ConfirmConsoleReady));
    let prepared = prepare_host(&host(), &confirmed()).unwrap();
    assert!(prepared.ready);
    assert_eq!(prepared.host_id, "manual-1");
    assert_eq!(prepared.display_name, "我的主机");
    assert_eq!(prepared.address.as_str(), "ps5.local");
    assert_eq!(prepared.registration_port, 9295);
}

#[test]
fn discovery_drives_profile_and_wakeup_with_default_tcp_session_port() {
    let mut host = host();
    host.discovery = Some(HostDiscoveryObservation {
        source: "lan-ddp".into(),
        protocol: Some("00030010".into()),
        confidence: 100,
        last_discovered_at: app_core::system_clock().now_rfc3339(),
        discovered_address: "192.168.1.2".into(),
        discovered_state: HostConnectionState::Standby,
        protocol_data: HostDiscoveryProtocolData {
            host_id: Some("aabbccddeeff".into()),
            protocol_version: Some("00030010".into()),
            host_request_port: Some(997),
            system_version: Some("8050001".into()),
            ..Default::default()
        },
    });
    let mut input = confirmed();
    input.profile = None;
    let prepared = prepare_host(&host, &input).unwrap();
    assert_eq!(prepared.profile, Some(RegistrationProtocolProfile::Ps5V1));
    assert_eq!(prepared.device_id.as_deref(), Some("aabbccddeeff"));
    assert_eq!(prepared.registration_port, 9295);
    assert_eq!(prepared.session_port, 9295);
    assert_eq!(
        prepared.requirements,
        vec![HostPreparationRequirement::WakeAndDiscover]
    );
    host.discovery.as_mut().unwrap().discovered_state = HostConnectionState::Ready;
    assert!(prepare_host(&host, &input).unwrap().ready);
    input.session_port = Some(9296);
    assert_eq!(prepare_host(&host, &input).unwrap().session_port, 9296);
    input.profile = Some(RegistrationProtocolProfile::Ps4V10);
    assert!(prepare_host(&host, &input).is_err());
}

#[test]
fn preparation_checks_ports_account_branch_and_existing_pairing() {
    let mut host = host();
    let mut input = confirmed();
    input.registration_port = Some(0);
    assert!(prepare_host(&host, &input).is_err());
    input.registration_port = None;
    input.session_port = Some(0);
    assert!(prepare_host(&host, &input).is_err());
    input.session_port = None;
    input.account_kind = RegistrationAccountKind::OnlineId;
    assert!(prepare_host(&host, &input).is_err());
    input.account_kind = RegistrationAccountKind::AccountId;
    host.registered_at = Some("2026-12-04T00:00:00Z".into());
    assert_eq!(
        prepare_host(&host, &input).unwrap().requirements,
        vec![HostPreparationRequirement::ConfirmReplacement]
    );
    input.replace_existing = true;
    assert!(prepare_host(&host, &input).unwrap().ready);
}
