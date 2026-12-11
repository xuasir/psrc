#[path = "../../psengine-remote/tests/psn_support/mod.rs"]
mod psn;
#[path = "support/remote_diagnostics.rs"]
mod remote_diagnostics;
#[path = "support/remote_faults.rs"]
mod remote_faults;
#[path = "support/remote_mapping.rs"]
mod remote_mapping;
use remote_mapping::Mapping;
#[path = "support/remote_host.rs"]
mod remote_host;
#[path = "../../psengine-remote/tests/support/mod.rs"]
mod rudp_peer;
#[path = "../../psengine-takion/tests/support/mod.rs"]
mod takion_peer;
use app_core::{HostRegistrationRecord, SessionPhase};
use app_session::{remote::*, *};
use psengine_remote::holepunch::*;
use psengine_takion::{media::*, senkusha::ProbeConfig};
use std::{
    net::{SocketAddr, UdpSocket},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
struct Hosts;
impl SessionHostResolver for Hosts {
    fn resolve_host(&self, id: &str) -> Result<app_core::HostDetail, SessionError> {
        let mut host = StubSessionAdapter.resolve_connection_target(id)?;
        if id == "console-ps4" {
            host.platform = app_core::HostPlatform::Ps4;
        }
        host.address = None;
        host.registration_record = None;
        host.registered_at = None;
        Ok(host)
    }
}
#[derive(Default)]
struct Records(Mutex<Vec<HostRegistrationRecord>>);
struct RecordSink(Arc<Records>);
impl RegistrationRecordSink for RecordSink {
    fn persist_registration_record(
        &self,
        _: &str,
        record: &HostRegistrationRecord,
    ) -> Result<HostRegistrationRecord, SessionError> {
        self.0 .0.lock().unwrap().push(record.clone());
        Ok(record.public_metadata())
    }
}
fn network() -> RemoteNetworkConfig {
    RemoteNetworkConfig {
        signal: psengine_remote::signaling::SignalConfig {
            stage_timeout: Duration::from_secs(3),
            ..psn::config()
        },
        holepunch: HolePunchConfig {
            stun: stun::StunConfig {
                discovery_url: None,
                servers: vec![],
                ..Default::default()
            },
            retry_interval: Duration::from_millis(20),
            ..Default::default()
        },
        rudp: rudp_peer::config(),
        addresses: vec!["127.0.0.1".parse().unwrap()],
        prepare_timeout: Duration::from_secs(8),
        registration_timeout: Duration::from_secs(3),
        ..Default::default()
    }
}
fn domain(records: Arc<Records>) -> SessionService<HostValidatingSessionAdapter<Hosts>> {
    domain_with_sink(Box::new(RecordSink(records)))
}
fn domain_with_sink(
    sink: Box<dyn RegistrationRecordSink>,
) -> SessionService<HostValidatingSessionAdapter<Hosts>> {
    SessionService::new_with_dependencies(
        HostValidatingSessionAdapter::new(Hosts),
        Box::new(psengine_registry::StatefulRegistrationEngine::new()),
        Box::new(psengine_ctrl::StatefulControlSessionEngine::new()),
        sink,
    )
    .with_media_engine(Box::new(LanMediaEngine::with_config(MediaNetworkConfig {
        start_timeout: Duration::from_secs(7),
        probe: ProbeConfig {
            min_mtu: 576,
            max_mtu: 576,
            ping_count: 1,
            candidate_attempts: 1,
            total_timeout: Duration::from_secs(2),
            phase_timeout: Duration::from_millis(100),
            fallback: false,
        },
        connection: takion_peer::config(),
        ..Default::default()
    })))
}
fn candidate(
    socket: &UdpSocket,
) -> (
    psengine_remote::signaling::ConnectionDescription,
    ProbeIdentity,
) {
    let mut description = psn::local_description();
    let identity = ProbeIdentity::random().unwrap();
    description.sid = identity.sid;
    description.hashed_id = identity.hashed_id.clone();
    description.candidates = vec![psengine_remote::signaling::Candidate {
        kind: psengine_remote::signaling::CandidateKind::Local,
        address: socket.local_addr().unwrap(),
        mapped: "0.0.0.0:0".parse().unwrap(),
    }];
    (description, identity)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_registration_control_probe_switch_and_media_reuse_original_ports() {
    full_remote(app_core::RemotePlayProtocolProfile::Ps5V1).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ps4_remote_complete_registration_control_switch_media_and_rebuild() {
    full_remote(app_core::RemotePlayProtocolProfile::Ps4V10).await;
}
async fn full_remote(profile: app_core::RemotePlayProtocolProfile) {
    let server = Arc::new(
        psn::Mock::new(
            if profile == app_core::RemotePlayProtocolProfile::Ps5V1 {
                psn::Mode::Normal
            } else {
                psn::Mode::Ps4Full
            },
            false,
        )
        .await,
    );
    server.delay_result(Duration::from_millis(80));
    let mapping = Arc::new(Mapping::default());
    let mut config = network();
    config.mapping = Some(mapping.clone());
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
    for generation in 0..2 {
        let nonce = [4 + generation as u8; 16];
        let control = UdpSocket::bind("127.0.0.1:0").unwrap();
        let data = UdpSocket::bind("127.0.0.1:0").unwrap();
        let (control_description, control_identity) = candidate(&control);
        let (data_description, data_identity) = candidate(&data);
        server.set_udp(vec![control_description, data_description]);
        let sources = Arc::new(Mutex::new(Vec::new()));
        let (switch_tx, switch_rx) = mpsc::channel();
        let (ack_tx, ack_rx) = mpsc::channel();
        let (stop_control, stopped_control) = mpsc::channel();
        let (data_punched, wait_for_data) = mpsc::channel();
        let late_identity =
            generation == 1 && profile == app_core::RemotePlayProtocolProfile::Ps5V1;
        let control_sources = sources.clone();
        let control_server = server.clone();
        let control_thread = std::thread::spawn(move || {
            let (socket, source) = remote_host::punch(control, control_identity, true);
            control_sources.lock().unwrap().push(source);
            // 恢复代同时遗漏注册与 nonce 的 FINISH，完整主线继续使用原控制端口。
            let finish = generation == 0;
            let (socket, registered) =
                remote_host::register_profile_with_finish(socket, &control_server, profile, finish);
            let mut peer = remote_host::ControlPeer::start_profile_with_finish(
                socket,
                nonce,
                profile,
                finish,
                Some(registered),
                late_identity.then_some(wait_for_data),
            );
            assert_eq!(peer.udp.socket.peer_addr().unwrap(), source);
            peer.wait_switch();
            peer.acknowledge_switch_delivery();
            switch_tx.send(()).unwrap();
            ack_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            peer.confirm_switch();
            stopped_control
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
        });
        let data_sources = sources.clone();
        let frame = 7 + generation as u16;
        let (_, picture) = remote_host::h264_sample();
        let (media_tx, media_rx) = mpsc::channel();
        let (stop_media, stopped_media) = mpsc::channel();
        let data_thread = std::thread::spawn(move || {
            if late_identity {
                data.set_read_timeout(Some(Duration::from_secs(16)))
                    .unwrap();
                data.peek_from(&mut [0; 1]).unwrap();
            }
            let (socket, source) = remote_host::punch(data, data_identity, false);
            if late_identity {
                data_punched.send(()).unwrap();
            }
            data_sources.lock().unwrap().push(source);
            let socket = remote_host::probe(socket);
            let mut host = remote_host::media_ready_profile(socket, nonce, profile);
            assert_eq!(host.peer, source);
            media_tx.send(()).unwrap();
            remote_host::send_picture(&mut host, frame, picture);
            remote_host::exchange_after_picture(&mut host, profile);
            stopped_media.recv_timeout(Duration::from_secs(3)).unwrap();
        });
        if generation == 0 {
            service
                .connect_remote(
                    if profile == app_core::RemotePlayProtocolProfile::Ps5V1 {
                        "console".into()
                    } else {
                        "console-ps4".into()
                    },
                    Some([0x11; 32]),
                )
                .unwrap();
        } else {
            service.resume().unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(if late_identity { 19 } else { 8 });
        let mut pin_sent = false;
        let mut switch_waiting = false;
        loop {
            service.poll_control_signal().unwrap();
            service.poll_media_signal().unwrap();
            let snapshot = service.snapshot();
            assert_ne!(snapshot.phase, SessionPhase::Error, "{snapshot:?}");
            if !pin_sent
                && snapshot
                    .message
                    .as_deref()
                    .is_some_and(|m| m.contains("PIN"))
            {
                service.submit_control_login_pin("0007".into()).unwrap();
                pin_sent = true;
            }
            switch_waiting |= switch_rx.try_recv().is_ok();
            if switch_waiting && service.media_probe_result().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "{snapshot:?}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(service.snapshot().phase, SessionPhase::Authenticating);
        assert_eq!(
            service.control_context().unwrap().identity.unwrap().source,
            psengine_ctrl::SessionIdentitySource::Host
        );
        assert_eq!(
            service.snapshot().recovery.resume_attempt,
            generation as u32
        );
        assert!(service.media_stream_info().is_none());
        assert!(media_rx.try_recv().is_err());
        // 继续驱动领域层，传输 ACK 单独到达期间，媒体握手必须保持关闭。
        let hold_until = Instant::now() + Duration::from_millis(60);
        while Instant::now() < hold_until {
            service.poll_control_signal().unwrap();
            service.poll_media_signal().unwrap();
            assert!(
                !service
                    .control_context()
                    .unwrap()
                    .stream_switch_acknowledged
            );
            assert_eq!(service.snapshot().phase, SessionPhase::Authenticating);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(media_rx.try_recv().is_err());
        ack_tx.send(()).unwrap();
        let mut received_picture = false;
        let mut sent_input = false;
        let mut received_audio = false;
        let mut received_rumble = false;
        loop {
            service.poll_control_signal().unwrap();
            service.poll_media_signal().unwrap();
            for event in service.drain_media_packets(32) {
                match event {
                    MediaEvent::Encoded(StreamEvent::Video(video)) => {
                        assert_eq!(video.frame, frame);
                        assert!(video.independent);
                        assert_eq!(video.data, picture);
                        received_picture = true;
                    }
                    MediaEvent::Encoded(StreamEvent::Audio(audio)) => {
                        assert_eq!(audio.data, [8, 9, 10]);
                        received_audio = true;
                    }
                    MediaEvent::Device(psengine_takion::device::DeviceFeedback::Rumble {
                        left: 80,
                        right: 160,
                        ..
                    }) => received_rumble = true,
                    _ => {}
                }
            }
            if received_picture
                && !sent_input
                && service.snapshot().phase == SessionPhase::Streaming
            {
                service
                    .update_input(psengine_takion::input::InputState {
                        buttons: 1,
                        ..Default::default()
                    })
                    .unwrap();
                service.update_input(Default::default()).unwrap();
                service.send_encoded_microphone([0x5a; 40]).unwrap();
                sent_input = true;
            }
            if sent_input && received_audio && received_rumble {
                break;
            }
            assert_ne!(
                service.snapshot().phase,
                SessionPhase::Error,
                "{:?}",
                service.snapshot()
            );
            assert!(
                Instant::now() < deadline,
                "等待首帧 {frame} 后的双向收发，audio={received_audio} rumble={received_rumble}，{:?}",
                service.snapshot()
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(pin_sent);
        assert!(
            service
                .control_context()
                .unwrap()
                .stream_switch_acknowledged
        );
        assert_eq!(records.0.lock().unwrap().len(), generation + 1);
        assert_eq!(records.0.lock().unwrap()[0].rp_key, "05".repeat(16));
        assert_eq!(
            service.control_context().unwrap().session_nonce,
            Some(nonce)
        );
        assert_eq!(service.snapshot().recovery.resume_attempt, 0);
        if generation == 0 {
            service
                .report_transport_interruption("本地媒体恢复验收".into())
                .unwrap();
            assert!(service.snapshot().recovery.interrupted);
        } else {
            service.disconnect();
        }
        stop_control.send(()).unwrap();
        stop_media.send(()).unwrap();
        control_thread.join().unwrap();
        data_thread.join().unwrap();
        let cleanup = service.take_remote_cleanup();
        tokio::task::spawn_blocking(move || {
            for item in cleanup {
                item.wait(Duration::from_secs(4)).unwrap();
            }
        })
        .await
        .unwrap();
        assert_eq!(server.deleted(), generation + 1);
        let source = sources.lock().unwrap();
        assert_eq!(source.len(), 2);
        assert_ne!(source[0], source[1]);
        for address in source.iter() {
            UdpSocket::bind(address).unwrap();
        }
        assert_eq!(mapping.added.lock().unwrap().len(), 2 * (generation + 1));
        assert_eq!(mapping.deleted.lock().unwrap().len(), 2 * (generation + 1));
        assert!(service.control_context().is_none());
    }
    Arc::try_unwrap(server).ok().unwrap().stop().await;
}
async fn wait_error(service: &mut SessionService<HostValidatingSessionAdapter<Hosts>>) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        service.poll_control_signal().unwrap();
        service.poll_media_signal().unwrap();
        if service.snapshot().phase == SessionPhase::Error {
            return;
        }
        assert!(Instant::now() < deadline, "{:?}", service.snapshot());
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_start_without_console_confirmation_waits_for_manual_retry() {
    let server = psn::Mock::new(psn::Mode::SilentStart, false).await;
    let mut service = domain(Arc::new(Records::default()));
    let mut config = network();
    config.signal.stage_timeout = Duration::from_millis(150);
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
    for requests in 1..=2 {
        wait_error(&mut service).await;
        let recovery = service.snapshot().recovery;
        assert!(!recovery.interrupted);
        assert_eq!(recovery.resume_attempt, 0);
        assert!(recovery
            .interruption_reason
            .unwrap()
            .contains("psn_reason=console_start_unconfirmed"));
        assert_eq!(
            server
                .captured()
                .iter()
                .filter(|r| r.path.ends_with("/commands"))
                .count(),
            requests
        );
        if requests == 1 {
            service.resume().unwrap();
        }
    }
    service.disconnect();
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_prepare_failure_restarts_psn_and_preserves_three_attempt_budget() {
    let server = psn::Mock::new(psn::Mode::UnavailableStart, false).await;
    let records = Arc::new(Records::default());
    let mut service = domain(records.clone());
    let mut config = network();
    config.signal.stage_timeout = Duration::from_millis(60);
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
    for attempt in 0..=3 {
        wait_error(&mut service).await;
        assert!(service
            .snapshot()
            .message
            .as_deref()
            .unwrap()
            .contains("http=503"));
        assert_eq!(service.snapshot().recovery.resume_attempt, attempt);
        assert_eq!(service.snapshot().recovery.interrupted, attempt < 3);
        if attempt < 3 {
            service.resume().unwrap();
            assert_eq!(service.snapshot().recovery.resume_attempt, attempt + 1);
        }
    }
    assert!(service.resume().is_err());
    assert_eq!(
        server
            .captured()
            .iter()
            .filter(|r| r.method == "POST" && r.path == "/api/sessionManager/v1/remotePlaySessions")
            .count(),
        4
    );
    assert_eq!(server.deleted(), 4);
    assert!(records.0.lock().unwrap().is_empty());
    service.disconnect();
    let cleanup = service.take_remote_cleanup();
    tokio::task::spawn_blocking(move || {
        for item in cleanup {
            item.wait(Duration::from_secs(2)).unwrap();
        }
    })
    .await
    .unwrap();
    server.stop().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_blocked_registration_releases_socket_mapping_and_psn_before_commit() {
    stop_blocked_registration(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_terminate_during_registration_preserves_reason_and_releases_ports() {
    stop_blocked_registration(true).await;
}
async fn stop_blocked_registration(host_terminate: bool) {
    let server = psn::Mock::new(psn::Mode::Normal, false).await;
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (description, identity) = candidate(&socket);
    server.set_udp(vec![description]);
    let (prepared_tx, prepared_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let (socket, source) = remote_host::punch(socket, identity, true);
        let mut peer = rudp_peer::Peer::handshake(socket, 1, false);
        let header = peer.header();
        let length = header
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .unwrap()
            .parse()
            .unwrap();
        peer.read_bytes(length);
        prepared_tx.send(source).unwrap();
        release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    });
    let mapping = Arc::new(Mapping::default());
    let mut config = network();
    config.mapping = Some(mapping.clone());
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
    service
        .connect_remote("console".into(), Some([0x11; 32]))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let source = loop {
        service.poll_control_signal().unwrap();
        if let Ok(source) = prepared_rx.try_recv() {
            break source;
        }
        assert!(Instant::now() < deadline, "{:?}", service.snapshot());
        tokio::time::sleep(Duration::from_millis(2)).await;
    };
    let before = Instant::now();
    if host_terminate {
        server.emit(psn::message(
            serde_json::json!({"action":"TERMINATE","reqId":200,"error":0,"connRequest":{}}),
        ));
        wait_error(&mut service).await;
        let failure = service.snapshot();
        assert!(
            failure
                .message
                .as_deref()
                .unwrap()
                .contains("主机终止远程会话"),
            "{failure:?}"
        );
        assert!(failure.recovery.interrupted);
    }
    service.disconnect();
    let cleanup = service.take_remote_cleanup();
    tokio::task::spawn_blocking(move || {
        for item in cleanup {
            item.wait(Duration::from_secs(2)).unwrap();
        }
    })
    .await
    .unwrap();
    assert!(before.elapsed() < Duration::from_secs(1));
    UdpSocket::bind(source).unwrap();
    release_tx.send(()).unwrap();
    peer.join().unwrap();
    assert!(records.0.lock().unwrap().is_empty());
    assert_eq!(server.deleted(), 1);
    assert_eq!(*mapping.deleted.lock().unwrap(), vec![source]);
    assert_eq!(service.snapshot().phase, SessionPhase::Idle);
    server.stop().await;
}
struct RejectSink;
impl RegistrationRecordSink for RejectSink {
    fn persist_registration_record(
        &self,
        _: &str,
        _: &HostRegistrationRecord,
    ) -> Result<HostRegistrationRecord, SessionError> {
        Err(SessionError::RegistrationStorage("本地凭据事务失败".into()))
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_credential_commit_stops_before_nonce_and_releases_original_control_port() {
    let server = Arc::new(psn::Mock::new(psn::Mode::Normal, false).await);
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (description, identity) = candidate(&socket);
    server.set_udp(vec![description]);
    let host_server = server.clone();
    let source = Arc::new(Mutex::new(None));
    let host_source = source.clone();
    let peer = std::thread::spawn(move || {
        let (socket, addr) = remote_host::punch(socket, identity, true);
        *host_source.lock().unwrap() = Some(addr);
        let socket = remote_host::register(socket, &host_server);
        socket
            .set_read_timeout(Some(Duration::from_millis(150)))
            .unwrap();
        let mut bytes = [0; 2048];
        // 注册ACK/FINISH可残留，确认随后的nonce握手始终未启动。
        while let Ok(n) = socket.recv(&mut bytes) {
            let packets = psengine_remote::rudp::wire::parse(&bytes[..n]).unwrap();
            assert!(packets
                .iter()
                .all(|p| p.kind != psengine_remote::rudp::wire::Kind::Init));
        }
    });
    let mut service = domain_with_sink(Box::new(RejectSink));
    service
        .configure_remote(
            RemoteConnector::new(
                tokio::runtime::Handle::current(),
                server.client.clone(),
                network(),
            )
            .unwrap(),
        )
        .unwrap();
    service
        .connect_remote("console".into(), Some([0x11; 32]))
        .unwrap();
    wait_error(&mut service).await;
    assert!(service.snapshot().message.unwrap().contains("凭据事务失败"));
    assert!(service.control_context().is_none());
    service.disconnect();
    let cleanup = service.take_remote_cleanup();
    tokio::task::spawn_blocking(move || {
        for item in cleanup {
            item.wait(Duration::from_secs(2)).unwrap();
        }
    })
    .await
    .unwrap();
    peer.join().unwrap();
    UdpSocket::bind(source.lock().unwrap().unwrap()).unwrap();
    assert_eq!(server.deleted(), 1);
    Arc::try_unwrap(server).ok().unwrap().stop().await;
}
#[test]
fn remote_media_activation_timeout_and_cancel_release_the_original_port() {
    use psengine_crypto::RegistrationCipherFamily;
    use psengine_takion::launch::{LaunchOptions, VideoCodec};
    use psengine_takion::TakionVersion;
    for cancelled in [false, true] {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(host_socket.local_addr().unwrap()).unwrap();
        let original = socket.local_addr().unwrap();
        let host = std::thread::spawn(move || {
            let socket = remote_host::probe(host_socket);
            socket
                .set_read_timeout(Some(Duration::from_millis(400)))
                .unwrap();
            let mut bytes = [0; 2048];
            assert!(socket.recv_from(&mut bytes).is_err());
        });
        let mut engine = LanMediaEngine::with_config(MediaNetworkConfig {
            start_timeout: Duration::from_millis(250),
            connection: takion_peer::config(),
            probe: ProbeConfig {
                min_mtu: 576,
                max_mtu: 576,
                ping_count: 1,
                candidate_attempts: 1,
                total_timeout: Duration::from_millis(150),
                phase_timeout: Duration::from_millis(100),
                fallback: false,
            },
            ..Default::default()
        });
        let peer = socket.peer_addr().unwrap();
        engine.install_remote_socket(socket).unwrap();
        engine
            .start(MediaStartRequest {
                host_id: "console".into(),
                peer,
                nonce: [4; 16],
                morning: zeroize::Zeroizing::new([5; 16]),
                family: RegistrationCipherFamily::Ps5,
                session_id: zeroize::Zeroizing::new("session".into()),
                options: LaunchOptions {
                    version: TakionVersion::Ps5,
                    width: 1280,
                    height: 720,
                    fps: 60,
                    bitrate_kbps: 10000,
                    mtu_in: 1454,
                    mtu_out: 1454,
                    rtt: Duration::from_millis(1),
                    codec: VideoCodec::H264,
                    dualsense: false,
                },
            })
            .unwrap();
        assert!(engine.activate_remote().is_err());
        assert!(engine
            .command(MediaCommand::Input(Default::default()))
            .is_err());
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut probed = false;
        loop {
            match engine.poll() {
                Some(MediaEngineEvent::Probed { .. }) => {
                    probed = true;
                    if cancelled {
                        engine.stop();
                        break;
                    }
                }
                Some(MediaEngineEvent::Failed { reason, .. }) => {
                    assert!(reason.contains("截止时间"));
                    break;
                }
                Some(MediaEngineEvent::Ready { .. }) => panic!("远程媒体应等待切换ACK"),
                _ => {}
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(probed);
        engine.stop();
        UdpSocket::bind(original).unwrap();
        host.join().unwrap();
    }
}
