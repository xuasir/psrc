use crate::error::{AppError, AppResult};

/// 就绪事实来自目标地址的实时 DDP 回应，与广播仓储快照分别持有。
pub(super) fn probe(host: &app_core::HostDetail) -> AppResult<bool> {
    let protocol = match host.platform {
        app_core::HostPlatform::Ps4 => psengine_discovery::DiscoveryProtocol::Ps4,
        app_core::HostPlatform::Ps5 => psengine_discovery::DiscoveryProtocol::Ps5,
        _ => return Err(AppError::InvalidParams("就绪确认需要明确的主机平台".into())),
    };
    let address = app_core::HostAddress::parse(host.address.as_deref().unwrap_or(""))
        .map_err(|error| AppError::InvalidParams(error.to_string()))?;
    let ready = psengine_discovery::probe_ready(&address, protocol, &Default::default())
        .map_err(|error| AppError::Internal(format!("主机就绪确认：{error}")))?;
    crate::shell::runtime_logs::record(
        "host.ready-probe",
        "hosts",
        serde_json::json!({"platform":host.platform, "ready":ready}),
    );
    Ok(ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_hosts::HostRepository;
    use std::net::UdpSocket;
    use std::time::Duration;

    #[test]
    fn manual_host_readiness_uses_a_live_unicast_reply() {
        let peer = UdpSocket::bind("127.0.0.1:9302").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let server = std::thread::spawn(move || {
            let mut request = [0; 2048];
            let (length, client) = peer.recv_from(&mut request).unwrap();
            assert!(std::str::from_utf8(&request[..length])
                .unwrap()
                .starts_with("SRCH * HTTP/1.1"));
            peer.send_to(b"HTTP/1.1 200 Ok\r\nhost-type:PS5\r\nhost-id:AABBCCDDEEFF\r\nhost-name:Ready Console\r\nhost-request-port:9295\r\ndevice-discovery-protocol-version:00030010\r\n\r\n", client).unwrap();
        });
        let repository = app_hosts::InMemoryHostRepository::empty();
        let host = repository
            .upsert_manual_host(app_core::ManualHostDraft {
                id: None,
                name: "Manual Console".into(),
                address: "127.0.0.1".into(),
                platform: app_core::HostPlatform::Ps5,
                labels: vec![],
                note: None,
            })
            .unwrap();
        assert!(probe(&host).unwrap());
        assert_eq!(
            repository.get_host_by_id(&host.id).unwrap().state,
            app_core::HostConnectionState::Offline
        );
        server.join().unwrap();
    }
}
