mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use psengine_remote::{signaling::*, RemoteError};
use psn_support::*;
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn posted_message(request: &Captured) -> Option<Value> {
    if !request.path.ends_with("/sessionMessage") {
        return None;
    }
    let payload = request.body["payload"].as_str().unwrap();
    let body = payload.strip_prefix("ver=1.0, type=text, body=").unwrap();
    Some(serde_json::from_str(body).unwrap())
}

#[tokio::test]
async fn local_psn_service_refreshes_token_and_negotiates_control_then_data() {
    let server = Mock::new(Mode::Normal, true).await;
    let vectors: Value = serde_json::from_str(include_str!("vectors/signaling.json")).unwrap();
    let exchange = &vectors["portExchange"];
    let hosts = exchange["hostSids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sid| {
            let mut host = local_description();
            host.sid = sid.as_u64().unwrap() as u16;
            host
        })
        .collect();
    server.set_udp(hosts);
    let token = CancellationToken::default();
    let result = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await;
    let mut session = result.unwrap();
    assert_eq!(session.phase(), SignalPhase::Created);
    assert_eq!(server.provider.refreshes.load(Ordering::SeqCst), 1);
    session.start(deadline(), &token).await.unwrap();
    let registration = session.registration_data().unwrap();
    assert_eq!(registration.custom[1], 7);
    let mut stale = notice(
        "psn:sessionManager:sys:remotePlaySession:deleted",
        serde_json::json!({}),
    );
    stale["sessionId"] = serde_json::json!("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
    server.emit(stale);
    for (round, port) in [RemotePort::Control, RemotePort::Data]
        .into_iter()
        .enumerate()
    {
        let remote = session
            .offer(port, local_description(), deadline(), &token)
            .await
            .unwrap();
        assert_eq!(json!(remote.sid), exchange["hostSids"][round]);
        session
            .accept(port, remote.candidates[0].clone(), deadline(), &token)
            .await
            .unwrap();
        session.mark_established(port).unwrap();
    }
    assert_eq!(session.phase(), SignalPhase::Established);
    assert!(session.discarded >= 2);
    session.close().await.unwrap();
    assert_eq!(session.phase(), SignalPhase::Closed);
    assert_eq!(server.deleted(), 1);
    let requests = server.captured();
    let snapshots = requests
        .iter()
        .enumerate()
        .filter(|(_, r)| r.method == "GET" && r.path.contains("/remotePlaySessions"))
        .collect::<Vec<_>>();
    assert_eq!(snapshots.len(), 6);
    let start_index = requests
        .iter()
        .position(|r| r.path.ends_with("/commands"))
        .unwrap();
    let first_message = requests
        .iter()
        .position(|r| r.path.ends_with("/sessionMessage"))
        .unwrap();
    for (index, snapshot) in &snapshots[..2] {
        assert!(*index < start_index);
        assert!(snapshot.path.ends_with("?view=v1.0"));
    }
    for (index, snapshot) in &snapshots[2..4] {
        assert!(start_index < *index && *index < first_message);
        assert!(snapshot.path.ends_with("/remotePlaySessions"));
    }
    for (round, (index, snapshot)) in snapshots[4..].iter().enumerate() {
        assert!(snapshot.path.ends_with("?view=v1.0"));
        let payload = requests[index + 1..]
            .iter()
            .find_map(posted_message)
            .unwrap();
        assert_eq!(payload["action"], "ACCEPT");
        assert_eq!(
            payload["reqId"],
            exchange["clientMessages"][round * 2 + 1][1]
        );
    }
    // 根据 example 各 HTTP 接口分别核对，防止启动头字段扩散到创建/消息/清理。
    for request in &requests {
        let header = |key: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.as_str())
        };
        let snapshot = request.method == "GET" && request.path.contains("/remotePlaySessions");
        assert_eq!(
            header("x-psn-session-manager-session-ids"),
            snapshot.then_some(ID)
        );
        assert_eq!(
            header("user-agent"),
            request
                .path
                .ends_with("/commands")
                .then_some("RpNetHttpUtilImpl")
        );
        assert_eq!(
            header("content-type"),
            (request.method != "GET").then_some("application/json; charset=utf-8")
        );
    }
    let start = requests
        .iter()
        .find(|r| r.path.ends_with("/commands"))
        .unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    let expected = format!(
        r#"{{"accountId":{ACCOUNT},"roomId":0,"sessionId":"{ID}","clientType":"Windows","data1":"{}","data2":"{}"}}"#,
        STANDARD.encode(*registration.data1),
        STANDARD.encode(*registration.data2)
    );
    assert_eq!(
        start.body["commandDetail"]["parameters"]["initialParams"],
        expected
    );
    assert_eq!(start.body["commandDetail"]["commandType"], "remotePlay");
    assert_eq!(start.body["commandDetail"]["messageDestination"], "SQS");
    assert_eq!(start.body["commandDetail"]["platform"], "PS5");
    assert_eq!(start.body["commandDetail"]["duid"], "11".repeat(32));
    let create = requests
        .iter()
        .find(|r| r.method == "POST" && r.path.ends_with("/remotePlaySessions"))
        .unwrap();
    let member = &create.body["remotePlaySessions"][0]["members"][0];
    assert_eq!(member["accountId"], "me");
    assert_eq!(member["deviceUniqueId"], "me");
    assert_eq!(member["platform"], "me");
    assert!(start
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == "Bearer new"));
    let posted: Vec<_> = requests.iter().filter_map(posted_message).collect();
    let outgoing = posted
        .iter()
        .filter(|p| p["action"] != "RESULT")
        .map(|p| json!([p["action"], p["reqId"], p["connRequest"]["peerSid"]]))
        .collect::<Vec<_>>();
    assert_eq!(json!(outgoing), exchange["clientMessages"]);
    assert!(
        posted
            .iter()
            .filter(|p| p["action"] == "RESULT" && p["reqId"] == 100)
            .count()
            >= 2
    );
    server.stop().await;
}

// example 启动入口实测输入：原始注册数据为 0..15，内层 Base64 省略填充。
const REFERENCE_REGISTRATION: &str = "QUFFQ0F3UUZCZ2NJQ1FvTERBME9Edw==";

#[tokio::test]
async fn port_exchange_only_requires_status_for_command_message_and_cleanup() {
    let server = Mock::new(Mode::PlainConfirmation, false).await;
    let token = CancellationToken::default();
    let mut session = open_start_session(&server, Duration::from_secs(1), &token).await;
    session.start(deadline(), &token).await.unwrap();
    session
        .offer(RemotePort::Control, local_description(), deadline(), &token)
        .await
        .unwrap();
    session.close().await.unwrap();
    assert_eq!(server.deleted(), 1);
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}

#[tokio::test]
async fn port_exchange_grants_the_result_its_own_window_after_the_offer() {
    let server = Mock::new(Mode::ManualNegotiation, false).await;
    let token = CancellationToken::default();
    let mut session = open_start_session(&server, Duration::from_millis(500), &token).await;
    session.start(deadline(), &token).await.unwrap();
    let host = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.emit(message(body("OFFER", 100)));
        let request = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if let Some(offer) = server
                    .captured()
                    .iter()
                    .filter_map(posted_message)
                    .find(|m| m["action"] == "OFFER")
                {
                    break offer["reqId"].as_u64().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.emit(message(
            json!({"action":"RESULT","reqId":request,"error":0,"connRequest":{}}),
        ));
    };
    let (result, ()) = tokio::join!(
        session.offer(RemotePort::Control, local_description(), deadline(), &token),
        host
    );
    assert_eq!(result.unwrap().sid, 22);
    session.close().await.unwrap();
    server.stop().await;
}

fn start_member(device: &str, platform: &str) -> Value {
    notice(
        "psn:sessionManager:sys:rps:members:created",
        json!({"members":[{"deviceUniqueId":device, "platform":platform}]}),
    )
}

fn start_registration(encoded: &str) -> Value {
    notice(
        "psn:sessionManager:sys:rps:customData1:updated",
        json!({"customData1":encoded}),
    )
}

async fn open_start_session(
    server: &Mock,
    window: Duration,
    token: &CancellationToken,
) -> PsnSession {
    let config = SignalConfig {
        stage_timeout: window,
        ..config()
    };
    PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config,
        deadline(),
        token,
    )
    .await
    .unwrap()
}

async fn wait_for_post(server: &Mock, path: &str) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while !server
            .captured()
            .iter()
            .any(|r| r.method == "POST" && r.path.ends_with(path))
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
}

#[test]
fn reference_start_registration_accepts_omitted_padding() {
    for value in [
        REFERENCE_REGISTRATION,
        REFERENCE_REGISTRATION.trim_end_matches('='),
    ] {
        assert_eq!(
            *decode_registration_data(value).unwrap(),
            std::array::from_fn(|i| i as u8)
        );
    }
}

#[tokio::test]
async fn reference_start_accepts_staggered_member_and_registration() {
    let server = Mock::new(Mode::SilentStart, false).await;
    let token = CancellationToken::default();
    let mut session = open_start_session(&server, Duration::from_millis(500), &token).await;
    let (result, _) = tokio::join!(session.start(deadline(), &token), async {
        wait_for_post(&server, "/commands").await;
        // 按 1:60 缩短参考的 30 秒窗口与第 18、33 秒两条推送。
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.emit(start_member(&"11".repeat(32), "REMOTE_PLAY"));
        tokio::time::sleep(Duration::from_millis(250)).await;
        server.emit(start_registration(REFERENCE_REGISTRATION));
    });
    result.unwrap();
    assert_eq!(session.phase(), SignalPhase::Started);
    assert_eq!(
        *session.registration_data().unwrap().custom,
        std::array::from_fn(|i| i as u8)
    );
    session.close().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn reference_start_keeps_target_member_received_during_creation() {
    let server = Mock::new(Mode::Silent, false).await;
    let token = CancellationToken::default();
    let (mut session, _) = tokio::join!(
        open_start_session(&server, Duration::from_millis(500), &token),
        async {
            wait_for_post(&server, "/remotePlaySessions").await;
            server.emit(start_member(&"11".repeat(32), "REMOTE_PLAY"));
            tokio::time::sleep(Duration::from_millis(300)).await;
            server.emit(notice(
                "psn:sessionManager:sys:remotePlaySession:created",
                json!({}),
            ));
            tokio::time::sleep(Duration::from_millis(250)).await;
            server.emit(start_member("me", "REMOTE_PLAY"));
        }
    );
    let vectors: Value = serde_json::from_str(include_str!("vectors/signaling.json")).unwrap();
    server.emit(start_registration(vectors["customData1"].as_str().unwrap()));
    session.start(deadline(), &token).await.unwrap();
    assert_eq!(session.phase(), SignalPhase::Started);
    session.close().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn reference_start_preserves_caller_deadline_and_reports_missing_notice() {
    let server = Mock::new(Mode::SilentStart, false).await;
    let token = CancellationToken::default();
    let mut session = open_start_session(&server, Duration::from_secs(1), &token).await;
    server.emit(start_member(&"11".repeat(32), "PS5"));
    let end = Instant::now() + Duration::from_millis(200);
    let (result, _) = tokio::join!(session.start(end, &token), async {
        tokio::time::sleep(Duration::from_millis(330)).await;
        server.emit(start_registration(REFERENCE_REGISTRATION));
    });
    assert!(
        matches!(
            result,
            Err(RemoteError::Timeout("等待PSN注册数据（主机已加入）"))
        ),
        "{result:?}"
    );
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}

#[tokio::test]
async fn lost_start_push_requires_same_session_account_and_console_in_snapshot() {
    let device = "11".repeat(32);
    let other_device = "22".repeat(32);
    for (owner, target, custom, missing) in [
        (
            ACCOUNT + 1,
            &device,
            REFERENCE_REGISTRATION,
            Some("console_start_unconfirmed"),
        ),
        (
            ACCOUNT,
            &other_device,
            REFERENCE_REGISTRATION,
            Some("console_start_unconfirmed"),
        ),
        (ACCOUNT, &device, "?", Some("registration_data_missing")),
        (ACCOUNT, &device, REFERENCE_REGISTRATION, None),
    ] {
        let server = Mock::new(Mode::SilentStart, false).await;
        let token = CancellationToken::default();
        let mut session = open_start_session(&server, Duration::from_millis(250), &token).await;
        let entry = |id: &str, account: u64, device: &str| {
            json!({
                "sessionId": id, "members": [{"accountId": account.to_string(), "deviceUniqueId": device}],
                "customData1": custom
            })
        };
        let rows = vec![
            entry("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", ACCOUNT, &device),
            entry(ID, owner, target),
        ];
        server.set_start_snapshot(json!({"remotePlaySessions": rows}));
        let result = session.start(deadline(), &token).await;
        if let Some(reason) = missing {
            assert_eq!(result.unwrap_err().psn_reason(), Some(reason));
        } else {
            result.unwrap();
            assert_eq!(
                *session.registration_data().unwrap().custom,
                std::array::from_fn(|i| i as u8)
            );
        }
        assert_eq!(
            server
                .captured()
                .iter()
                .filter(|r| r.path.ends_with("/commands"))
                .count(),
            1
        );
        session.close().await.unwrap();
        server.stop().await;
    }
}

#[tokio::test]
async fn reference_start_duplicates_and_foreign_members_do_not_renew_the_window() {
    let server = Mock::new(Mode::SilentStart, false).await;
    let token = CancellationToken::default();
    let mut session = open_start_session(&server, Duration::from_millis(500), &token).await;
    let registration = start_registration(REFERENCE_REGISTRATION);
    server.emit(registration.clone());
    let (result, _) = tokio::join!(session.start(deadline(), &token), async {
        let mut foreign = start_member(&"11".repeat(32), "REMOTE_PLAY");
        foreign["body"]["data"]["members"][0]["accountId"] = json!((ACCOUNT + 1).to_string());
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.emit(registration);
        server.emit(foreign);
        server.emit(start_member(&"22".repeat(32), "REMOTE_PLAY"));
        tokio::time::sleep(Duration::from_millis(350)).await;
        server.emit(start_member(&"11".repeat(32), "PS5"));
    });
    assert!(
        matches!(
            result,
            Err(RemoteError::Timeout("等待PSN主机加入（已收到注册数据）"))
        ),
        "{result:?}"
    );
    let snapshots = server
        .captured()
        .into_iter()
        .filter(|r| r.method == "GET" && r.path.ends_with("/remotePlaySessions"))
        .count();
    // 首个有效通知的一次快照，加上截止时的一次补查。
    assert_eq!(snapshots, 2);
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
#[tokio::test]
async fn ps4_wakeup_uses_profile_base_and_learns_device_from_membership() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps4,
        None,
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    session.start(deadline(), &token).await.unwrap();
    // PS4成员通知给出设备身份；本用例首个主机为22。
    assert_eq!(session.device(), Some([0x22; 32]));
    let requests = server.captured();
    let request = requests
        .iter()
        .find(|r| r.path.contains("/remoteConsole/wakeUp"))
        .unwrap();
    assert!(request.path.ends_with("?platform=PS4"));
    assert_eq!(request.body["data"]["protocolVer"], "10.0");
    assert_eq!(request.body["data"]["sessionId"], ID);
    for request in requests.iter().filter(|r| {
        r.path.contains("/remoteConsole/wakeUp") || r.path.ends_with("/baseUrls/userProfile")
    }) {
        let header = |key: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(header("user-agent"), Some("RpNetHttpUtilImpl"));
        assert_eq!(header("connection"), Some("Keep-Alive"));
        assert_eq!(
            header("content-type"),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(header("x-psn-session-manager-session-ids"), None);
    }
    session.close().await.unwrap();
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
#[tokio::test]
async fn cancellation_after_creation_deletes_member_and_ends_notification_task() {
    let server = Mock::new(Mode::SilentStart, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    let now = Instant::now();
    let (result, _) = tokio::join!(session.start(deadline(), &token), async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        token.cancel();
    });
    assert!(matches!(result, Err(RemoteError::Cancelled)));
    assert!(now.elapsed() < Duration::from_millis(400));
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
#[tokio::test]
async fn dropping_session_schedules_member_cleanup_and_idle_poll_keeps_session() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    session
        .poll(Instant::now() + Duration::from_millis(2), &token)
        .await
        .unwrap();
    assert_eq!(session.phase(), SignalPhase::Created);
    drop(session);
    tokio::time::timeout(Duration::from_secs(1), async {
        while server.deleted() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
#[tokio::test]
async fn conflicting_offer_deletes_session_and_preserves_protocol_error() {
    let server = Mock::new(Mode::Conflict, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    session.start(deadline(), &token).await.unwrap();
    assert!(matches!(
        session
            .offer(RemotePort::Control, local_description(), deadline(), &token)
            .await,
        Err(RemoteError::Phase("同请求ID的OFFER冲突"))
    ));
    assert_eq!(session.phase(), SignalPhase::Closed);
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
#[tokio::test]
async fn websocket_pong_timeout_and_http_overlapping_queue_pressure_are_bounded() {
    let server = Mock::new(Mode::NoPong, false).await;
    let token = CancellationToken::default();
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    assert!(matches!(
        session.poll(deadline(), &token).await,
        Err(RemoteError::Timeout("推送PONG"))
    ));
    assert_eq!(server.deleted(), 1);
    server.stop().await;
    let server = Mock::new(Mode::Flood, false).await;
    let mut config = config();
    config.notices = 1;
    let result = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config,
        deadline(),
        &token,
    )
    .await;
    assert!(matches!(result, Err(RemoteError::Backpressure)));
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}

#[tokio::test]
async fn uppercase_console_duid_leave_and_foreign_console_during_create() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    // 在创建阶段先混入同账号另一台 64 位 DUID + REMOTE_PLAY 平台的主机通知，不得误认成客户端。
    server.emit(notice(
        "psn:sessionManager:sys:rps:members:created",
        json!({
            "members": [{
                "deviceUniqueId": "22".repeat(32),
                "accountId": ACCOUNT.to_string(),
                "platform": "REMOTE_PLAY"
            }]
        }),
    ));
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0xab; 32]),
        config(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    // 主机退出使用大写十六进制 DUID，仍应准确识别目标主机并中断会话。
    server.emit(notice(
        "psn:sessionManager:sys:rps:members:deleted",
        json!({
            "members": [{
                "deviceUniqueId": "AB".repeat(32),
                "accountId": ACCOUNT.to_string()
            }]
        }),
    ));
    assert!(matches!(
        session.poll(deadline(), &token).await,
        Err(RemoteError::PsnTransport("远程成员退出"))
    ));
    session.close().await.unwrap();
    server.stop().await;
}
