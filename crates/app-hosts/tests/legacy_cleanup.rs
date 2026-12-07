use app_hosts::{migrate_legacy_demo_snapshot, HostRepository, InMemoryHostRepository};

#[test]
fn cleanup_keeps_real_hosts_and_real_credentials_with_similar_names() {
    let repo = InMemoryHostRepository::seeded();
    let mut hosts: Vec<_> = repo
        .list_hosts()
        .iter()
        .map(|host| repo.get_host_by_id(&host.id).unwrap())
        .collect();
    hosts[0].registration_record.as_mut().unwrap().rp_regist_key =
        "00112233445566778899aabbccddeeff".into();
    hosts[0].registration_record.as_mut().unwrap().rp_key =
        "ffeeddccbbaa99887766554433221100".into();
    let mut real = hosts[0].clone();
    real.id = "real-console".into();
    real.name = "My PS5".into();
    real.address = Some("192.0.2.20".into());
    hosts.push(real);
    let mut paired = hosts[0].clone();
    paired.registration_record.as_mut().unwrap().credential_ref = Some("a".repeat(32));
    hosts.push(paired);
    let mut snapshot =
        serde_json::json!({ "hosts": hosts, "discovery_status": repo.get_discovery_status() });
    // 旧开发存储曾丢失 seed provenance；精确样例签名仍可识别。
    for host in snapshot["hosts"].as_array_mut().unwrap() {
        host["discovery"] = serde_json::Value::Null;
    }
    let migrated = migrate_legacy_demo_snapshot(&serde_json::to_vec(&snapshot).unwrap())
        .unwrap()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&migrated).unwrap();
    assert_eq!(value["hosts"].as_array().unwrap().len(), 2);
    assert_eq!(value["hosts"][0]["id"], "real-console");
    assert_eq!(
        value["hosts"][1]["registrationRecord"]["credentialRef"],
        "a".repeat(32)
    );
    assert!(migrate_legacy_demo_snapshot(&migrated).unwrap().is_none());
}
