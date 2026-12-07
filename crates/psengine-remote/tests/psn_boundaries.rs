mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_remote::{signaling::*, RemoteError};
use psn_support::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

async fn started(server: &Mock, token: &CancellationToken) -> PsnSession {
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        token,
    )
    .await
    .unwrap();
    session.start(deadline(), token).await.unwrap();
    session
}
async fn until_discarded(session: &mut PsnSession, token: &CancellationToken, previous: u64) {
    let end = deadline();
    while session.discarded == previous {
        assert!(Instant::now() < end);
        session
            .poll(Instant::now() + Duration::from_millis(30), token)
            .await
            .unwrap();
    }
}
async fn until_error(session: &mut PsnSession, token: &CancellationToken) -> RemoteError {
    let end = deadline();
    loop {
        assert!(Instant::now() < end);
        if let Err(error) = session
            .poll(Instant::now() + Duration::from_millis(30), token)
            .await
        {
            return error;
        }
    }
}
fn members_deleted(device: &str, account: u64) -> Value {
    notice(
        "psn:sessionManager:sys:rps:members:deleted",
        json!({"members":[{"deviceUniqueId":device,"accountId":account.to_string()}]}),
    )
}

#[tokio::test]
async fn foreign_member_deletion_cannot_terminate_owned_session() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    for device in ["11".repeat(32), "me".into()] {
        let previous = session.discarded;
        server.emit(members_deleted(&device, ACCOUNT + 1));
        until_discarded(&mut session, &token, previous).await;
        assert_eq!(session.phase(), SignalPhase::Started);
        assert!(session.registration_data().is_ok());
        assert_eq!(server.deleted(), 0);
    }
    session.close().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn foreign_scope_and_peer_account_are_discarded_before_termination() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    let mut foreign_session = notice(
        "psn:sessionManager:sys:remotePlaySession:deleted",
        json!({}),
    );
    foreign_session["sessionId"] = json!("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
    let mut foreign_target = message(body("TERMINATE", 200));
    foreign_target["to"]["accountId"] = json!((ACCOUNT + 1).to_string());
    let mut foreign_peer = body("TERMINATE", 201);
    foreign_peer["connRequest"]["localPeerAddr"]["accountId"] = json!((ACCOUNT + 1).to_string());
    for event in [foreign_session, foreign_target, message(foreign_peer)] {
        let previous = session.discarded;
        server.emit(event);
        until_discarded(&mut session, &token, previous).await;
        assert_eq!(session.phase(), SignalPhase::Started);
        assert_eq!(server.deleted(), 0);
    }
    session.close().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn terminal_notifications_close_and_clear_registration_once() {
    for event in [
        message(body("TERMINATE", 200)),
        members_deleted(&"11".repeat(32), ACCOUNT),
        members_deleted("me", ACCOUNT),
        notice(
            "psn:sessionManager:sys:remotePlaySession:deleted",
            json!({}),
        ),
    ] {
        let server = Mock::new(Mode::Normal, false).await;
        let token = CancellationToken::default();
        let mut session = started(&server, &token).await;
        server.emit(event);
        assert!(matches!(
            until_error(&mut session, &token).await,
            RemoteError::PsnTransport(_)
        ));
        assert_eq!(session.phase(), SignalPhase::Closed);
        assert!(session.registration_data().is_err());
        session.close().await.unwrap();
        assert_eq!(server.deleted(), 1);
        assert!(session
            .offer(RemotePort::Control, local_description(), deadline(), &token)
            .await
            .is_err());
        server.stop().await;
    }
}

#[tokio::test]
async fn negotiation_preconditions_preserve_the_phase_for_a_valid_retry() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    assert!(session
        .offer(RemotePort::Data, local_description(), deadline(), &token)
        .await
        .is_err());
    assert!(session.mark_established(RemotePort::Control).is_err());
    assert_eq!(session.phase(), SignalPhase::Started);
    let remote = session
        .offer(RemotePort::Control, local_description(), deadline(), &token)
        .await
        .unwrap();
    let mut foreign = remote.candidates[0].clone();
    foreign.address.set_port(foreign.address.port() + 1);
    assert!(session
        .accept(RemotePort::Control, foreign, deadline(), &token)
        .await
        .is_err());
    assert!(session
        .accept(
            RemotePort::Data,
            remote.candidates[0].clone(),
            deadline(),
            &token
        )
        .await
        .is_err());
    assert_eq!(session.phase(), SignalPhase::ControlNegotiating);
    assert_eq!(server.deleted(), 0);
    session
        .accept(
            RemotePort::Control,
            remote.candidates[0].clone(),
            deadline(),
            &token,
        )
        .await
        .unwrap();
    assert!(session.mark_established(RemotePort::Data).is_err());
    session.mark_established(RemotePort::Control).unwrap();
    assert_eq!(session.phase(), SignalPhase::ControlEstablished);
    session.close().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn rejected_result_and_invalid_accept_close_with_the_original_error() {
    for scenario in 0..3 {
        let server = Mock::new(Mode::Normal, false).await;
        let token = CancellationToken::default();
        let mut session = started(&server, &token).await;
        let result = if scenario == 0 {
            server.emit(message(
                json!({"action":"RESULT","reqId":1,"error":701,"connRequest":{}}),
            ));
            session
                .offer(RemotePort::Control, local_description(), deadline(), &token)
                .await
        } else {
            let remote = session
                .offer(RemotePort::Control, local_description(), deadline(), &token)
                .await
                .unwrap();
            let mut accept = body("ACCEPT", 900);
            if scenario == 1 {
                accept["connRequest"]["sid"] = json!(33);
            } else {
                accept["connRequest"] = json!({});
            }
            server.emit(message(accept));
            session
                .accept(
                    RemotePort::Control,
                    remote.candidates[0].clone(),
                    deadline(),
                    &token,
                )
                .await
        };
        match scenario {
            0 => assert!(
                matches!(result, Err(RemoteError::SignalRejected(701))),
                "{result:?}"
            ),
            1 => assert!(
                matches!(result, Err(RemoteError::Phase("ACCEPT会话身份冲突"))),
                "{result:?}"
            ),
            _ => assert!(
                matches!(result, Err(RemoteError::Invalid("主机ACCEPT缺少描述"))),
                "{result:?}"
            ),
        }
        assert_eq!(session.phase(), SignalPhase::Closed);
        assert_eq!(server.deleted(), 1);
        server.stop().await;
    }
}

#[tokio::test]
async fn cancellation_during_accept_acknowledgement_awaits_session_cleanup() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    let remote = session
        .offer(RemotePort::Control, local_description(), deadline(), &token)
        .await
        .unwrap();
    server.delay_result(Duration::from_millis(200));
    let now = Instant::now();
    let (result, _) = tokio::join!(
        session.accept(
            RemotePort::Control,
            remote.candidates[0].clone(),
            deadline(),
            &token
        ),
        async {
            let end = deadline();
            loop {
                let ack_received = server
                    .captured()
                    .iter()
                    .filter_map(|request| request.body["payload"].as_str())
                    .filter_map(|payload| payload.strip_prefix("ver=1.0, type=text, body="))
                    .filter_map(|payload| serde_json::from_str::<Value>(payload).ok())
                    .any(|body| body["action"] == "RESULT" && body["reqId"] == 101);
                if ack_received {
                    token.cancel();
                    break;
                }
                assert!(Instant::now() < end);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    );
    assert!(matches!(result, Err(RemoteError::Cancelled)), "{result:?}");
    assert!(now.elapsed() < Duration::from_millis(400));
    assert_eq!(session.phase(), SignalPhase::Closed);
    assert_eq!(server.deleted(), 1);
    session.close().await.unwrap();
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}

#[tokio::test]
async fn conflicting_registration_data_closes_and_clears_the_secret() {
    let server = Mock::new(Mode::Normal, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    server.emit(notice(
        "psn:sessionManager:sys:rps:customData1:updated",
        json!({"customData1":STANDARD.encode(STANDARD.encode([9u8; 16]))}),
    ));
    assert!(matches!(
        until_error(&mut session, &token).await,
        RemoteError::Phase("远程注册数据冲突")
    ));
    assert_eq!(session.phase(), SignalPhase::Closed);
    assert!(session.registration_data().is_err());
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}

#[tokio::test]
async fn real_psn_48_hex_client_duid_joins_and_terminates_on_deletion() {
    let server = Mock::new(Mode::ClientDuid48, false).await;
    let token = CancellationToken::default();
    let mut session = started(&server, &token).await;
    assert_eq!(session.phase(), SignalPhase::Started);
    let client_duid = "0000000700410080341d63c6deb8cc3428013f4311a9440e";
    server.emit(members_deleted(client_duid, ACCOUNT));
    assert!(matches!(
        until_error(&mut session, &token).await,
        RemoteError::PsnTransport(_)
    ));
    assert_eq!(session.phase(), SignalPhase::Closed);
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
