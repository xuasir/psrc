mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use psengine_remote::{signaling::*, RemoteError};
use psn_support::*;
use serde_json::Value;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
#[tokio::test]
async fn local_psn_service_refreshes_token_and_negotiates_control_then_data() {
    let server = Mock::new(Mode::Normal, true).await;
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
    assert_eq!(session.registration_data().unwrap().custom[1], 7);
    let mut stale = notice(
        "psn:sessionManager:sys:remotePlaySession:deleted",
        serde_json::json!({}),
    );
    stale["sessionId"] = serde_json::json!("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
    server.emit(stale);
    for port in [RemotePort::Control, RemotePort::Data] {
        if port == RemotePort::Data {
            server.emit(message(body("OFFER", 102)));
        }
        let remote = session
            .offer(port, local_description(), deadline(), &token)
            .await
            .unwrap();
        assert_eq!(remote.sid, 22);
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
    assert_eq!(snapshots.len(), 2);
    for (round, (index, snapshot)) in snapshots.iter().enumerate() {
        assert!(snapshot.path.ends_with("?view=v1.0"));
        let next = requests[index + 1..]
            .iter()
            .find(|r| r.path.ends_with("/sessionMessage"))
            .unwrap();
        let payload: Value = serde_json::from_str(
            next.body["payload"]
                .as_str()
                .unwrap()
                .strip_prefix("ver=1.0, type=text, body=")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(payload["action"], "ACCEPT");
        assert_eq!(payload["reqId"], 2 + round * 2);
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
    let initial: Value = serde_json::from_str(
        start.body["commandDetail"]["parameters"]["initialParams"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(initial["accountId"], ACCOUNT);
    assert_eq!(initial["sessionId"], ID);
    assert_eq!(initial["clientType"], "Windows");
    assert_eq!(initial["roomId"], 0);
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
    let posted = requests
        .iter()
        .filter(|r| r.path.ends_with("/sessionMessage"))
        .map(|r| {
            serde_json::from_str::<Value>(
                r.body["payload"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("ver=1.0, type=text, body=")
                    .unwrap(),
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let outgoing = posted
        .iter()
        .filter(|p| p["action"] != "RESULT")
        .map(|p| p["reqId"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(outgoing, vec![1, 2, 3, 4]);
    assert!(
        posted
            .iter()
            .filter(|p| p["action"] == "RESULT" && p["reqId"] == 100)
            .count()
            >= 2
    );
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
