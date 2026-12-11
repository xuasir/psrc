mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use psengine_remote::{signaling::*, RemoteError};
use psn_support::*;
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[tokio::test]
async fn slow_create_keeps_the_original_post_and_trace_scope() {
    const ATTEMPT: &str = "12345678-1234-4234-8234-123456789abc";
    struct ScopedCredentials(Arc<Credentials>);
    impl PsnCredentialProvider for ScopedCredentials {
        fn credentials<'a>(
            &'a self,
            refresh: bool,
            until: Instant,
            token: &'a CancellationToken,
        ) -> CredentialsFuture<'a> {
            assert!(REMOTE_LOG_CONTEXT
                .try_with(|scope| scope
                    .as_ref()
                    .is_some_and(|scope| scope.attempt_id.as_deref() == Some(ATTEMPT)
                        && scope.operation_id == "session-open"))
                .unwrap_or(false));
            self.0.credentials(refresh, until, token)
        }
    }
    let server = Mock::new(Mode::DelayedCreate, false).await;
    server.delay_create(5300);
    let client = Arc::new(
        PsnClient::new(
            ACCOUNT,
            Arc::new(ScopedCredentials(server.provider.clone())),
            Endpoints::local(server.base_url()).unwrap(),
        )
        .unwrap(),
    );
    let context = RemoteLogContext {
        operation_id: "session-open".into(),
        attempt_id: Some(ATTEMPT.into()),
    };
    REMOTE_LOG_CONTEXT
        .scope(Some(context), async {
            let mut session = PsnSession::open(
                client.clone(),
                HostPlatform::Ps5,
                Some([0x11; 32]),
                SignalConfig::default(),
                Instant::now() + Duration::from_secs(12),
                &CancellationToken::default(),
            )
            .await
            .unwrap();
            assert_eq!(session.id(), ID);
            session.close().await.unwrap();
        })
        .await;
    assert_eq!(
        server
            .captured()
            .iter()
            .filter(|r| r.method == "POST")
            .count(),
        1
    );
    assert_eq!(server.deleted(), 1);
    assert!(client.pending_creations().is_empty());
    server.stop().await;
}
fn budget() -> SignalConfig {
    SignalConfig {
        creation_timeout: Duration::from_millis(200),
        cleanup_timeout: Duration::from_millis(80),
        ..config()
    }
}
async fn open(server: &Mock, token: &CancellationToken) -> psengine_remote::Result<PsnSession> {
    PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        budget(),
        deadline(),
        token,
    )
    .await
}
async fn wait_created_post(server: &Mock) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while !server
            .captured()
            .iter()
            .any(|r| r.method == "POST" && r.path.ends_with("remotePlaySessions"))
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn cancelled_or_dropped_create_waits_for_committed_id_and_deletes_owned_member() {
    for dropped in [false, true] {
        let server = Mock::new(Mode::DelayedCreate, false).await;
        let token = CancellationToken::default();
        let client = server.client.clone();
        let task_token = token.clone();
        let task = tokio::spawn(async move {
            PsnSession::open(
                client,
                HostPlatform::Ps5,
                Some([0x11; 32]),
                budget(),
                deadline(),
                &task_token,
            )
            .await
        });
        wait_created_post(&server).await;
        if dropped {
            task.abort();
            let _ = task.await;
            tokio::time::timeout(Duration::from_millis(400), async {
                while server.deleted() == 0 {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            })
            .await
            .unwrap();
        } else {
            token.cancel();
            assert!(matches!(task.await.unwrap(), Err(RemoteError::Cancelled)));
        }
        assert_eq!(server.deleted(), 1);
        assert!(server.client.pending_creations().is_empty());
        assert_eq!(
            server
                .captured()
                .iter()
                .filter(|r| r.method == "POST")
                .count(),
            1
        );
        server.stop().await;
    }
}
#[tokio::test]
async fn refused_connection_before_post_leaves_no_creation_to_recover() {
    let server = Mock::new(Mode::RefusedCreateConnection, false).await;
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::PsnTransport("create_session"))
    ));
    assert!(server.client.pending_creations().is_empty());
    assert!(server.captured().iter().all(|r| r.method == "GET"));
    server.stop().await;
}

#[tokio::test]
async fn lost_response_uses_snapshot_context_and_excludes_foreign_session_from_delete() {
    let server = Mock::new(Mode::LostCreate, false).await;
    let foreign = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let mut notice = notice(
        "psn:sessionManager:sys:remotePlaySession:created",
        json!({}),
    );
    notice["sessionId"] = json!(foreign);
    server.emit(notice);
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::PsnTransport("create_session"))
    ));
    let captured = server.captured();
    let queries = captured
        .iter()
        .filter(|r| r.method == "GET" && r.path.contains("remotePlaySessions"))
        .collect::<Vec<_>>();
    assert_eq!(queries.len(), 2);
    assert_eq!(server.deleted(), 1);
    assert_eq!(
        captured.iter().find(|r| r.method == "DELETE").unwrap().path,
        format!("/api/sessionManager/v1/remotePlaySessions/{ID}/members/me")
    );
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn missing_ownership_blocks_new_create_and_safe_retry_reconciles_the_same_context() {
    let server = Mock::new(Mode::UncertainCreate, false).await;
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::CleanupPending { .. })
    ));
    let pending = server.client.pending_creations();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].candidates, [ID]);
    assert!(pending[0].confirmed.is_empty());
    assert_eq!(server.deleted(), 0);
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::CleanupPending { .. })
    ));
    assert_eq!(
        server
            .captured()
            .iter()
            .filter(|r| r.method == "POST")
            .count(),
        1
    );
    server.verify_creation(true);
    server
        .client
        .retry_creation(
            &pending[0].push_context,
            &[],
            deadline(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(server.deleted(), 1);
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn lost_notification_retains_context_and_accepts_only_bounded_retry_candidates() {
    let server = Mock::new(Mode::SilentLostCreate, false).await;
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::CleanupPending { .. })
    ));
    let pending = server.client.pending_creations().pop().unwrap();
    assert!(pending.candidates.is_empty());
    assert!(matches!(
        server
            .client
            .retry_creation(
                &pending.push_context,
                &vec![ID.into(); 9],
                deadline(),
                &CancellationToken::default()
            )
            .await,
        Err(RemoteError::Backpressure)
    ));
    assert_eq!(server.deleted(), 0);
    server
        .client
        .retry_creation(
            &pending.push_context,
            &[ID.into()],
            deadline(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(server.deleted(), 1);
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn rejected_push_preserves_service_error_without_refresh_or_creation() {
    let server = Mock::new(Mode::RejectedPush, false).await;
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::Service(403))
    ));
    assert_eq!(
        server
            .provider
            .refreshes
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(!server.captured().iter().any(|r| r.method == "POST"));
    let diagnostic = server.client.last_failure().unwrap();
    assert_eq!(diagnostic.operation, "push_handshake");
    assert_eq!(diagnostic.status, 403);
    assert_eq!(diagnostic.service_code.as_deref(), Some("push_forbidden"));
    assert!(!serde_json::to_string(&diagnostic)
        .unwrap()
        .contains("secret"));
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn rejected_create_and_failed_delete_have_distinct_cleanup_outcomes() {
    let server = Mock::new(Mode::RejectedCreate, false).await;
    assert!(matches!(
        open(&server, &CancellationToken::default()).await,
        Err(RemoteError::Service(403))
    ));
    assert_eq!(
        server
            .provider
            .refreshes
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(server.client.pending_creations().is_empty());
    assert_eq!(server.deleted(), 0);
    let diagnostic = server.client.last_failure().unwrap();
    assert_eq!(diagnostic.operation, "create_session");
    assert_eq!(diagnostic.status, 403);
    assert_eq!(diagnostic.service_code.as_deref(), Some("2182118"));
    assert!(!serde_json::to_string(&diagnostic)
        .unwrap()
        .contains("secret"));
    server.stop().await;
    let server = Mock::new(Mode::Normal, false).await;
    let mut session = open(&server, &CancellationToken::default()).await.unwrap();
    server.fail_deletes(1);
    assert!(matches!(
        session.close().await,
        Err(RemoteError::CleanupPending { .. })
    ));
    drop(session);
    let pending = server.client.pending_creations().pop().unwrap();
    assert_eq!(pending.confirmed, [ID]);
    assert_eq!(server.deleted(), 1);
    server.verify_creation(false);
    server
        .client
        .retry_creation(
            &pending.push_context,
            &[],
            deadline(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(server.deleted(), 2);
    assert!(server.client.pending_creations().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn session_drop_from_foreign_thread_keeps_cleanup_responsibility() {
    let server = Mock::new(Mode::Normal, false).await;
    let session = open(&server, &CancellationToken::default()).await.unwrap();
    std::thread::spawn(move || drop(session)).join().unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while server.deleted() == 0 || !server.client.pending_creations().is_empty() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(server.deleted(), 1);
    server.stop().await;
}
