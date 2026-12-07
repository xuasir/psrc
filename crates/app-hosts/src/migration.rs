use crate::{state::RepoState, HostRepoError};

/// 精确识别旧版本内置样例；真实凭据或真实发现记录优先保留。
pub fn migrate_legacy_demo_snapshot(bytes: &[u8]) -> Result<Option<Vec<u8>>, HostRepoError> {
    let Ok(mut state) = serde_json::from_slice::<RepoState>(bytes) else {
        return Ok(None);
    };
    let before = state.hosts.len();
    state.hosts.retain(|host| !legacy_demo(host));
    if before == state.hosts.len() {
        return Ok(None);
    }
    state.discovery_status.running = false;
    serde_json::to_vec_pretty(&state)
        .map(Some)
        .map_err(|_| HostRepoError::Unavailable)
}

fn legacy_demo(host: &app_core::HostDetail) -> bool {
    let observed = host.discovery.as_ref().is_some_and(|observation| {
        !matches!(observation.source.as_str(), "seed" | "stub-scan" | "stub")
    });
    if observed
        || host
            .registration_record
            .as_ref()
            .is_some_and(|record| record.credential_ref.is_some() || record.target.is_some())
    {
        return false;
    }
    match (
        host.id.as_str(),
        host.name.as_str(),
        host.address.as_deref(),
    ) {
        ("ps5-living-room", "Living Room PS5", Some("192.168.50.28")) => {
            host.registration_record.as_ref().map_or(true, |record| {
                record.rp_regist_key == "00112233445566778899aabbccddeeff"
                    && record.rp_key == "ffeeddccbbaa99887766554433221100"
                    && record.server_mac == "aabbccddeeff"
            })
        }
        ("ps4-bedroom", "Bedroom PS4 Pro", Some("192.168.50.31"))
        | ("manual-remote", "Manual Remote Host", None) => host.registration_record.is_none(),
        _ => false,
    }
}
