//! 真实子进程崩溃后，复用宿主文件适配器验证创建责任恢复。
#[path = "../../../src-tauri/src/mods/session/creation_store.rs"]
mod host_store;
mod psn_support;
use app_core::{CancellationToken, HostPlatform};
use host_store::FileCreationStore;
use psengine_remote::{signaling::*, RemoteError};
use psn_support::*;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "psrc-journal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn restored_client(server: &Mock, dir: &Directory) -> Arc<PsnClient> {
    let client = PsnClient::new(
        ACCOUNT,
        server.provider.clone(),
        Endpoints::local(server.base_url()).unwrap(),
    )
    .unwrap();
    client
        .attach_creation_store(Arc::new(
            FileCreationStore::open(dir.0.clone(), ACCOUNT).unwrap(),
        ))
        .unwrap();
    Arc::new(client)
}
fn child(server: &Mock, dir: &Directory, mode: &str) -> Process {
    Process(
        Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "crash_child"])
            .env("PSRC_JOURNAL_DIR", &dir.0)
            .env("PSRC_JOURNAL_URL", server.base_url())
            .env("PSRC_JOURNAL_CASE", mode)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    )
}
#[test]
#[ignore = "由崩溃恢复测试以子进程运行"]
fn crash_child() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let client = Arc::new(
            PsnClient::new(
                ACCOUNT,
                Arc::new(Credentials::default()),
                Endpoints::local(&std::env::var("PSRC_JOURNAL_URL").unwrap()).unwrap(),
            )
            .unwrap(),
        );
        client
            .attach_creation_store(Arc::new(
                FileCreationStore::open(
                    PathBuf::from(std::env::var_os("PSRC_JOURNAL_DIR").unwrap()),
                    ACCOUNT,
                )
                .unwrap(),
            ))
            .unwrap();
        if std::env::var("PSRC_JOURNAL_CASE").unwrap() == "confirmed" {
            let _session = PsnSession::open(
                client,
                HostPlatform::Ps5,
                Some([0x11; 32]),
                SignalConfig {
                    stage_timeout: Duration::from_secs(30),
                    ..config()
                },
                deadline(),
                &CancellationToken::default(),
            )
            .await
            .unwrap();
            // 跳过Drop，模拟已确认UUID之后的进程崩溃。
            std::process::exit(23);
        }
        tokio::spawn(async move {
            let _session = PsnSession::open(
                client,
                HostPlatform::Ps5,
                Some([0x11; 32]),
                SignalConfig {
                    stage_timeout: Duration::from_secs(30),
                    ..config()
                },
                deadline(),
                &CancellationToken::default(),
            )
            .await;
            std::future::pending::<()>().await;
        });
        std::future::pending::<()>().await;
    });
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn confirmed_crash_recovers_owned_uuid_before_new_post_and_clears_disk() {
    let server = Mock::new(Mode::Normal, false).await;
    let dir = Directory::new();
    let mut process = child(&server, &dir, "confirmed");
    let status = tokio::task::spawn_blocking(move || process.0.wait().unwrap())
        .await
        .unwrap();
    assert_eq!(status.code(), Some(23));
    let client = restored_client(&server, &dir);
    assert_eq!(client.pending_creations()[0].confirmed, [ID]);
    let mut session = PsnSession::open(
        client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &CancellationToken::default(),
    )
    .await
    .unwrap();
    let requests = server.captured();
    let cleanup_index = requests.iter().position(|r| r.method == "DELETE").unwrap();
    let new_post = requests
        .iter()
        .enumerate()
        .filter(|(_, r)| r.method == "POST" && r.path.ends_with("remotePlaySessions"))
        .nth(1)
        .unwrap()
        .0;
    assert!(cleanup_index < new_post);
    assert!(client.pending_creations().is_empty());
    session.close().await.unwrap();
    drop(session);
    drop(client);
    let restored = restored_client(&server, &dir);
    assert!(restored.pending_creations().is_empty());
    assert_eq!(server.deleted(), 2);
    drop(restored);
    server.stop().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killed_post_without_uuid_restores_context_and_requires_verified_candidate() {
    let server = Mock::new(Mode::HeldCreate, false).await;
    let dir = Directory::new();
    let mut process = child(&server, &dir, "lost");
    let end = Instant::now() + Duration::from_secs(3);
    while !server.captured().iter().any(|r| r.method == "POST") {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(FileCreationStore::open(dir.0.clone(), ACCOUNT).is_err());
    process.0.kill().unwrap();
    process.0.wait().unwrap();
    drop(process);
    let client = restored_client(&server, &dir);
    let pending = client.pending_creations().pop().unwrap();
    assert!(pending.submitted);
    assert!(pending.candidates.is_empty());
    assert!(matches!(
        PsnSession::open(
            client.clone(),
            HostPlatform::Ps5,
            Some([0x11; 32]),
            config(),
            deadline(),
            &CancellationToken::default()
        )
        .await,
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
    let foreign = "cccccccc-cccc-4ccc-8ccc-cccccccccccc".to_owned();
    client
        .retry_creation(
            &pending.push_context,
            &[foreign, ID.into()],
            deadline(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(server.deleted(), 1);
    assert!(server
        .captured()
        .iter()
        .filter(|r| r.method == "DELETE")
        .all(|r| r.path.contains(ID)));
    drop(client);
    assert!(restored_client(&server, &dir)
        .pending_creations()
        .is_empty());
    server.stop().await;
}
#[derive(Default)]
struct Store {
    bytes: Mutex<Option<Vec<u8>>>,
    writes: AtomicUsize,
    fail_from: AtomicUsize,
}
impl CreationStore for Store {
    fn load(&self) -> psengine_remote::Result<Option<Vec<u8>>> {
        Ok(self.bytes.lock().unwrap().clone())
    }
    fn store(&self, bytes: &[u8]) -> psengine_remote::Result<()> {
        let count = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        let fail = self.fail_from.load(Ordering::SeqCst);
        if fail > 0 && count >= fail {
            return Err(RemoteError::CreationStorage("模拟写入失败".into()));
        }
        *self.bytes.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}
#[tokio::test]
async fn storage_failure_blocks_post_or_keeps_remote_proof_for_safe_retry() {
    for fail_from in [2, 3] {
        let server = Mock::new(Mode::Normal, false).await;
        let store = Arc::new(Store::default());
        store.fail_from.store(fail_from, Ordering::SeqCst);
        server.client.attach_creation_store(store.clone()).unwrap();
        assert!(matches!(
            PsnSession::open(
                server.client.clone(),
                HostPlatform::Ps5,
                Some([0x11; 32]),
                config(),
                deadline(),
                &CancellationToken::default()
            )
            .await,
            Err(RemoteError::CreationStorage(_))
        ));
        assert_eq!(
            server
                .captured()
                .iter()
                .filter(|r| r.method == "POST")
                .count(),
            usize::from(fail_from == 3)
        );
        assert_eq!(server.deleted(), 0);
        store.fail_from.store(0, Ordering::SeqCst);
        server
            .client
            .recover_creations(deadline(), &CancellationToken::default())
            .await
            .unwrap();
        assert_eq!(server.deleted(), usize::from(fail_from == 3));
        assert!(server.client.pending_creations().is_empty());
        let snapshot: Value = serde_json::from_slice(&store.load().unwrap().unwrap()).unwrap();
        assert!(snapshot["records"].as_array().unwrap().is_empty());
        server.stop().await;
    }
}
#[tokio::test]
async fn restart_recovers_late_scoped_notice_before_new_post() {
    const OLD_ID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    const CONTEXT: &str = "77777777-7777-4777-8777-777777777777";
    let server = Mock::new(Mode::Normal, false).await;
    let store = Arc::new(Store::default());
    *store.bytes.lock().unwrap() = Some(serde_json::to_vec(&json!({
        "version":1,"account_id":ACCOUNT,"records":[{"push_context":CONTEXT,"submitted":true,"candidates":[],"confirmed":[]}]
    })).unwrap());
    server.client.attach_creation_store(store.clone()).unwrap();
    // 参考推送将 UUID 放在 body.data，会话关联值放在顶层 contexts 数组。
    let created = |id: &str, account: u64, context: &str| {
        json!({
            "dataType":"psn:sessionManager:sys:remotePlaySession:created", "to":{"accountId":account.to_string()},
            "body":{"data":{"sessionId":id}}, "contexts":[{"contextId":context,"sequenceNumber":1}]
        })
    };
    server.emit(created(ID, ACCOUNT + 1, CONTEXT));
    server.emit(created(ID, ACCOUNT, ID));
    server.emit(created(OLD_ID, ACCOUNT, CONTEXT));
    let mut session = PsnSession::open(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        config(),
        deadline(),
        &CancellationToken::default(),
    )
    .await
    .unwrap();
    let requests = server.captured();
    let deleted = requests.iter().position(|r| r.method == "DELETE").unwrap();
    let created = requests.iter().position(|r| r.method == "POST").unwrap();
    assert!(deleted < created);
    assert_eq!(
        requests[deleted].path,
        format!("/api/sessionManager/v1/remotePlaySessions/{OLD_ID}/members/me")
    );
    assert_eq!(server.deleted(), 1);
    session.close().await.unwrap();
    let journal: Value =
        serde_json::from_slice(store.bytes.lock().unwrap().as_deref().unwrap()).unwrap();
    assert_eq!(journal["records"], json!([]));
    server.stop().await;
}

#[tokio::test]
async fn connection_with_silent_history_preserves_evidence_and_bounds_retries() {
    const OLD_CONTEXT: &str = "77777777-7777-4777-8777-777777777777";
    const OLD_ID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    for mode in [Mode::Normal, Mode::SilentLostCreate] {
        let server = Mock::new(mode, false).await;
        let store = Arc::new(Store::default());
        let old =
            json!({"push_context":OLD_CONTEXT,"submitted":true,"candidates":[],"confirmed":[]});
        *store.bytes.lock().unwrap() = Some(
            serde_json::to_vec(&json!({
                "version":1,"account_id":ACCOUNT,"records":[old]
            }))
            .unwrap(),
        );
        server.client.attach_creation_store(store.clone()).unwrap();
        let history = CreationHistory::before_connection(&server.client);
        let token = CancellationToken::default();
        let open = || {
            PsnSession::open_with_history(
                server.client.clone(),
                HostPlatform::Ps5,
                Some([0x11; 32]),
                SignalConfig {
                    cleanup_timeout: Duration::from_millis(90),
                    ..config()
                },
                deadline(),
                &token,
                &history,
            )
        };
        if mode == Mode::Normal {
            let mut session = open().await.unwrap();
            assert_eq!(
                server
                    .captured()
                    .iter()
                    .filter(|r| r.path.starts_with("/np/serveraddr"))
                    .count(),
                1
            );
            assert_eq!(
                server.client.pending_creations()[0].push_context,
                OLD_CONTEXT
            );
            assert_eq!(server.deleted(), 0);
            let discarded = session.discarded;
            server.emit(json!({
                "dataType":"psn:sessionManager:sys:rps:members:created",
                "to":{"accountId":ACCOUNT.to_string()},
                "body":{"data":{"members":[{"deviceUniqueId":"11".repeat(32),"accountId":ACCOUNT.to_string()}]}},
                "contexts":[{"contextId":OLD_CONTEXT}]
            }));
            server.emit(json!({
                "dataType":"psn:sessionManager:sys:remotePlaySession:created",
                "to":{"accountId":ACCOUNT.to_string()}, "body":{"data":{"sessionId":OLD_ID}},
                "contexts":[{"contextId":OLD_CONTEXT}]
            }));
            // 复用推送时，带旧 context 的无 sessionId 成员和有 UUID 的旧通知均被隔离。
            for _ in 0..2 {
                session
                    .poll_during(deadline(), Duration::from_millis(250), &token)
                    .await
                    .unwrap();
            }
            assert_eq!(session.discarded, discarded + 2);
            session.close().await.unwrap();
            let saved: Value = serde_json::from_slice(&store.load().unwrap().unwrap()).unwrap();
            assert_eq!(saved["records"].as_array().unwrap().len(), 1);
            assert_eq!(saved["records"][0]["confirmed"], json!([OLD_ID]));
            assert_eq!(server.deleted(), 1);
            assert!(server
                .captured()
                .iter()
                .filter(|r| r.method == "DELETE")
                .all(|r| r.path.contains(ID)));
        } else {
            assert!(matches!(
                open().await,
                Err(RemoteError::CleanupPending { .. })
            ));
            assert!(
                matches!(open().await, Err(RemoteError::CleanupPending { cause, .. }) if matches!(*cause, RemoteError::CreationUnverified))
            );
            let saved: Value = serde_json::from_slice(&store.load().unwrap().unwrap()).unwrap();
            assert_eq!(saved["records"][0], old);
            assert_eq!(saved["records"].as_array().unwrap().len(), 2);
            assert_eq!(server.deleted(), 0);
        }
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
async fn unsubmitted_restart_discards_local_preparation_without_network() {
    let server = Mock::new(Mode::Normal, false).await;
    let store = Arc::new(Store::default());
    *store.bytes.lock().unwrap() = Some(serde_json::to_vec(&json!({
        "version":1,"account_id":ACCOUNT,"records":[{"push_context":ID,"submitted":false,"candidates":[],"confirmed":[]}]
    })).unwrap());
    server.client.attach_creation_store(store).unwrap();
    let token = CancellationToken::default();
    token.cancel();
    assert!(matches!(
        server.client.recover_creations(deadline(), &token).await,
        Err(RemoteError::Cancelled)
    ));
    assert_eq!(server.client.pending_creations().len(), 1);
    server
        .client
        .recover_creations(deadline(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(server.client.pending_creations().is_empty());
    assert!(server.captured().is_empty());
    server.stop().await;
}
#[tokio::test]
async fn delete_success_followed_by_disk_failure_is_idempotent_after_restart() {
    let server = Mock::new(Mode::Normal, false).await;
    let store = Arc::new(Store::default());
    *store.bytes.lock().unwrap() = Some(serde_json::to_vec(&json!({
        "version":1,"account_id":ACCOUNT,"records":[{"push_context":ID,"submitted":true,"candidates":[ID],"confirmed":[ID]}]
    })).unwrap());
    let make_client = || {
        let client = PsnClient::new(
            ACCOUNT,
            server.provider.clone(),
            Endpoints::local(server.base_url()).unwrap(),
        )
        .unwrap();
        client.attach_creation_store(store.clone()).unwrap();
        client
    };
    let first = make_client();
    store.fail_from.store(1, Ordering::SeqCst);
    assert!(matches!(
        first
            .recover_creations(deadline(), &CancellationToken::default())
            .await,
        Err(RemoteError::CreationStorage(_))
    ));
    assert_eq!(server.deleted(), 1);
    drop(first);
    store.fail_from.store(0, Ordering::SeqCst);
    let second = make_client();
    second
        .recover_creations(deadline(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(server.deleted(), 2);
    assert!(second.pending_creations().is_empty());
    server.stop().await;
}
#[test]
fn journal_rejects_corruption_wrong_identity_version_and_evidence_budget() {
    let record = json!({"push_context":ID,"submitted":true,"candidates":[ID],"confirmed":[ID]});
    let snapshot = |records: Value| json!({"version":1,"account_id":ACCOUNT,"records":records});
    let mut bad_version = snapshot(json!([]));
    bad_version["version"] = json!(2);
    let mut wrong_account = snapshot(json!([]));
    wrong_account["account_id"] = json!(ACCOUNT + 1);
    let mut forged = record.clone();
    forged["confirmed"] = json!(["cccccccc-cccc-4ccc-8ccc-cccccccccccc"]);
    let mut oversized = record.clone();
    oversized["candidates"] = json!(vec![ID; 9]);
    let cases = vec![
        b"broken".to_vec(),
        vec![b' '; 65537],
        serde_json::to_vec(&bad_version).unwrap(),
        serde_json::to_vec(&wrong_account).unwrap(),
        serde_json::to_vec(&snapshot(json!([record.clone(), record.clone()]))).unwrap(),
        serde_json::to_vec(&snapshot(json!([forged]))).unwrap(),
        serde_json::to_vec(&snapshot(json!([oversized]))).unwrap(),
        serde_json::to_vec(&snapshot(json!(vec![record; 9]))).unwrap(),
    ];
    for bytes in cases {
        let store = Arc::new(Store::default());
        *store.bytes.lock().unwrap() = Some(bytes);
        let client = PsnClient::new(
            ACCOUNT,
            Arc::new(Credentials::default()),
            Endpoints::local("http://127.0.0.1:1/").unwrap(),
        )
        .unwrap();
        assert!(matches!(
            client.attach_creation_store(store),
            Err(RemoteError::CreationStorage(_))
        ));
        assert!(!client.has_creation_store());
    }
}

#[tokio::test]
async fn unscoped_foreign_notice_during_recovery_does_not_pollute_deferred_history() {
    const OLD_CONTEXT: &str = "77777777-7777-4777-8777-777777777777";
    const FOREIGN_ID: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    let server = Mock::new(Mode::Normal, false).await;
    let store = Arc::new(Store::default());
    let old = json!({"push_context":OLD_CONTEXT,"submitted":true,"candidates":[],"confirmed":[]});
    *store.bytes.lock().unwrap() = Some(
        serde_json::to_vec(&json!({
            "version":1,"account_id":ACCOUNT,"records":[old]
        }))
        .unwrap(),
    );
    server.client.attach_creation_store(store.clone()).unwrap();
    let history = CreationHistory::before_connection(&server.client);
    // 恢复等待期间到达无 contexts 的无关会话创建通知，核验不归属后不得污染历史记录。
    server.emit(json!({
        "dataType":"psn:sessionManager:sys:remotePlaySession:created",
        "to":{"accountId":ACCOUNT.to_string()},
        "body":{"data":{"sessionId":FOREIGN_ID}}
    }));
    let token = CancellationToken::default();
    let mut session = PsnSession::open_with_history(
        server.client.clone(),
        HostPlatform::Ps5,
        Some([0x11; 32]),
        SignalConfig {
            cleanup_timeout: Duration::from_millis(90),
            ..config()
        },
        deadline(),
        &token,
        &history,
    )
    .await
    .unwrap();
    let pending = server.client.pending_creations();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].push_context, OLD_CONTEXT);
    assert!(pending[0].candidates.is_empty());
    session.close().await.unwrap();
    let saved: Value = serde_json::from_slice(&store.load().unwrap().unwrap()).unwrap();
    assert_eq!(saved["records"], json!([old]));
    server.stop().await;
}
