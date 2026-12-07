//! 复用完整加密对端，验证失败时的媒体门控和领域清理确认。
use super::*;
use psengine_remote::RemoteError;
use psengine_takion::wire::{Chunk, ControlPacket};
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    SilentData,
    CancelData,
    TerminateData,
    LostSwitchAck,
    Terminate,
    MemberExit,
}
struct DelayedMapping {
    inner: Mapping,
    fail_data_delete: bool,
}
impl PortMappingProvider for DelayedMapping {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        lease: Duration,
        deadline: Instant,
        token: &'a app_core::CancellationToken,
    ) -> MappingFuture<'a, SocketAddr> {
        self.inner.add(local, lease, deadline, token)
    }
    fn delete(&self, local: SocketAddr, deadline: Instant) -> MappingFuture<'_, ()> {
        Box::pin(async move {
            let data = self.inner.added.lock().unwrap().get(1) == Some(&local);
            tokio::time::sleep(Duration::from_millis(if data { 80 } else { 10 })).await;
            self.inner.delete(local, deadline).await?;
            if data && self.fail_data_delete {
                Err(RemoteError::Gateway(501))
            } else {
                Ok(())
            }
        })
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_data_candidates_fail_and_release_both_mappings() {
    remote_fault(Fault::SilentData, false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn data_cancel_waits_for_partial_mapping_and_reports_delete_failure() {
    for failed_delete in [false, true] {
        remote_fault(Fault::CancelData, failed_delete).await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn psn_terminate_during_data_punch_awaits_partial_mapping_cleanup() {
    remote_fault(Fault::TerminateData, false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_switch_ack_keeps_media_closed_and_reclaims_original_ports() {
    remote_fault(Fault::LostSwitchAck, false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_psn_terminate_stops_workers_and_cleans_session() {
    remote_fault(Fault::Terminate, false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_member_exit_stops_workers_and_cleans_session() {
    remote_fault(Fault::MemberExit, false).await;
}
async fn remote_fault(fault: Fault, failed_delete: bool) {
    let server = Arc::new(psn::Mock::new(psn::Mode::Normal, false).await);
    let control = UdpSocket::bind("127.0.0.1:0").unwrap();
    let data = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (control_description, control_identity) = candidate(&control);
    let (data_description, data_identity) = candidate(&data);
    server.set_udp(vec![control_description, data_description]);
    let mapping = Arc::new(DelayedMapping {
        inner: Mapping::default(),
        fail_data_delete: failed_delete,
    });
    let mut config = network();
    config.mapping = Some(mapping.clone());
    config.holepunch.attempts = if matches!(fault, Fault::CancelData | Fault::TerminateData) {
        40
    } else {
        8
    };
    config.rudp.retries = 8;
    let records = Arc::new(Records::default());
    let mut service = domain(records.clone());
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
    let (stop_control, control_stopped) = mpsc::channel();
    let (stop_data, data_stopped) = mpsc::channel();
    let (observed, observation) = mpsc::channel();
    let control_server = server.clone();
    let control_thread = std::thread::spawn(move || {
        let (socket, _) = remote_host::punch(control, control_identity, true);
        let socket = remote_host::register(socket, &control_server);
        let mut peer = remote_host::ControlPeer::start(socket, [4; 16]);
        if !matches!(
            fault,
            Fault::SilentData | Fault::CancelData | Fault::TerminateData
        ) {
            peer.wait_switch();
            if fault != Fault::LostSwitchAck {
                peer.acknowledge_switch();
            }
        }
        control_stopped
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
    });
    let data_thread = std::thread::spawn(move || {
        if matches!(
            fault,
            Fault::SilentData | Fault::CancelData | Fault::TerminateData
        ) {
            data.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut bytes = [0; 2048];
            let (n, _) = data.recv_from(&mut bytes).unwrap();
            assert_eq!(
                ProbePacket::parse(&bytes[..n]).unwrap().kind,
                ProbeKind::Request
            );
            observed.send(()).unwrap();
            data_stopped.recv_timeout(Duration::from_secs(10)).unwrap();
        } else {
            let (socket, _) = remote_host::punch(data, data_identity, false);
            let socket = remote_host::probe(socket);
            if fault == Fault::LostSwitchAck {
                observed.send(()).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_millis(20)))
                    .unwrap();
                let mut bytes = [0; 2048];
                while data_stopped.try_recv().is_err() {
                    if let Ok((n, _)) = socket.recv_from(&mut bytes) {
                        if let Ok(packet) = ControlPacket::parse(&bytes[..n]) {
                            assert_ne!(packet.chunk, Chunk::Init, "切换ACK前媒体保持关闭");
                        }
                    }
                }
            } else {
                let _host = remote_host::media_ready(socket, [4; 16]);
                observed.send(()).unwrap();
                data_stopped.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        }
    });
    service
        .connect_remote("console".into(), Some([0x11; 32]))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut pin_sent = false;
    let mut data_seen = false;
    let mut running_notice = false;
    loop {
        service.poll_control_signal().unwrap();
        service.poll_media_signal().unwrap();
        let snapshot = service.snapshot();
        if !pin_sent
            && snapshot
                .message
                .as_deref()
                .is_some_and(|m| m.contains("PIN"))
        {
            service.submit_control_login_pin("0007".into()).unwrap();
            pin_sent = true;
        }
        data_seen |= observation.try_recv().is_ok();
        if fault == Fault::CancelData && data_seen {
            assert_eq!(snapshot.phase, SessionPhase::Authenticating);
            service.disconnect();
            break;
        }
        if fault == Fault::TerminateData && data_seen && !running_notice {
            server.emit(psn::message(psn::body("TERMINATE", 200)));
            running_notice = true;
        }
        if snapshot.phase == SessionPhase::Streaming && !running_notice {
            assert!(matches!(fault, Fault::Terminate | Fault::MemberExit));
            assert!(
                service
                    .control_context()
                    .unwrap()
                    .stream_switch_acknowledged
            );
            if fault == Fault::Terminate {
                server.emit(psn::message(psn::body("TERMINATE", 200)));
            } else {
                server.emit(psn::notice("psn:sessionManager:sys:rps:members:deleted", json!({
                    "members":[{"deviceUniqueId":"11".repeat(32),"platform":"PS5","accountId":psn::ACCOUNT.to_string()}]
                })));
            }
            running_notice = true;
        }
        if snapshot.phase == SessionPhase::Error {
            break;
        }
        assert!(Instant::now() < deadline, "{snapshot:?}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(pin_sent);
    assert!(data_seen || matches!(fault, Fault::Terminate | Fault::MemberExit));
    if fault == Fault::CancelData {
        assert_eq!(service.snapshot().phase, SessionPhase::Idle);
    } else {
        let snapshot = service.snapshot();
        assert_eq!(snapshot.phase, SessionPhase::Error);
        assert!(snapshot.recovery.interrupted);
        let reason = snapshot.message.unwrap();
        match fault {
            Fault::SilentData => assert!(reason.contains("双向候选探测"), "{reason}"),
            Fault::LostSwitchAck => assert!(
                reason.contains("重传") || reason.contains("切换"),
                "{reason}"
            ),
            Fault::Terminate | Fault::TerminateData => assert!(reason.contains("终止"), "{reason}"),
            Fault::MemberExit => assert!(reason.contains("成员退出"), "{reason}"),
            _ => unreachable!(),
        }
        service.disconnect();
    }
    let cleanup = service.take_remote_cleanup();
    assert!(!cleanup.is_empty());
    tokio::task::spawn_blocking(move || {
        for item in cleanup {
            let result = item.wait(Duration::from_secs(3));
            if failed_delete {
                assert!(result.unwrap_err().contains("端口映射清理失败"));
            } else {
                result.unwrap();
            }
        }
    })
    .await
    .unwrap();
    // 确认返回时，较慢的数据映射删除已经结束，原端口可以重新绑定。
    let added = mapping.inner.added.lock().unwrap().clone();
    let deleted = mapping.inner.deleted.lock().unwrap().clone();
    assert_eq!(added.len(), 2);
    assert_eq!(deleted.len(), 2);
    for address in &added {
        assert!(deleted.contains(address));
        UdpSocket::bind(address).unwrap();
    }
    assert_eq!(server.deleted(), 1);
    assert_eq!(records.0.lock().unwrap().len(), 1);
    assert!(service.control_context().is_none());
    stop_control.send(()).unwrap();
    stop_data.send(()).unwrap();
    control_thread.join().unwrap();
    data_thread.join().unwrap();
    Arc::try_unwrap(server).ok().unwrap().stop().await;
}
