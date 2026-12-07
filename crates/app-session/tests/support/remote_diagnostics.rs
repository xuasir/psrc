//! PSN 失败诊断与预准备资源回收的共享生命周期验收。
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_default_gateway_discovery_completes_cleanup_before_psn_requests() {
    let server = psn::Mock::new(psn::Mode::Normal, false).await;
    let mut service = domain(Arc::new(Records::default()));
    let mut config = network();
    config.addresses.clear();
    service
        .configure_remote(
            RemoteConnector::new(
                tokio::runtime::Handle::current(),
                server.client.clone(),
                config,
            )
            .unwrap(),
        )
        .unwrap();
    service
        .connect_remote("console".into(), Some([0x11; 32]))
        .unwrap();
    service.disconnect();
    let cleanup = service.take_remote_cleanup();
    tokio::task::spawn_blocking(move || {
        assert!(!cleanup.is_empty());
        for item in cleanup {
            item.wait(Duration::from_secs(2)).unwrap();
        }
    })
    .await
    .unwrap();
    assert!(server.captured().is_empty());
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn psn_rejection_keeps_interface_diagnostics_and_releases_prepared_candidates() {
    for (mode, interface, code, deleted) in [
        (
            psn::Mode::RejectedPush,
            "push_handshake",
            "push_forbidden",
            0,
        ),
        (psn::Mode::RejectedCreate, "create_session", "2182118", 0),
        (psn::Mode::RejectedStart, "start_ps5", "start_forbidden", 1),
    ] {
        let server = psn::Mock::new(mode, false).await;
        let mapping = Arc::new(Mapping::default());
        let records = Arc::new(Records::default());
        let mut service = domain(records.clone());
        let mut config = network();
        config.mapping = Some(mapping.clone());
        service
            .configure_remote(
                RemoteConnector::new(
                    tokio::runtime::Handle::current(),
                    server.client.clone(),
                    config,
                )
                .unwrap(),
            )
            .unwrap();
        service
            .connect_remote("console".into(), Some([0x11; 32]))
            .unwrap();
        wait_error(&mut service).await;
        let snapshot = service.snapshot();
        let reason = snapshot.recovery.interruption_reason.unwrap();
        assert!(
            reason.contains(&format!(
                "interface={interface} http=403 service_code={code} response=json"
            )),
            "{reason}"
        );
        assert!(!reason.contains("secret"));
        assert!(records.0.lock().unwrap().is_empty());
        service.disconnect();
        let cleanup = service.take_remote_cleanup();
        let cleanup_result = tokio::task::spawn_blocking(move || {
            cleanup
                .into_iter()
                .map(|item| item.wait(Duration::from_secs(2)))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap();
        for result in cleanup_result {
            if deleted == 0 {
                assert!(result
                    .unwrap_err()
                    .contains(&format!("interface={interface}")));
            } else {
                result.unwrap();
            }
        }
        assert_eq!(server.deleted(), deleted);
        assert!(server.client.pending_creations().is_empty());
        let added = mapping.added.lock().unwrap();
        assert_eq!(*added, *mapping.deleted.lock().unwrap());
        assert_eq!(added.len(), usize::from(deleted == 1));
        for address in added.iter() {
            UdpSocket::bind(address).unwrap();
        }
        drop(added);
        server.stop().await;
    }
}
