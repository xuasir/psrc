use super::*;

#[test]
fn streaming_failure_summary_keeps_protocol_codes_and_redacts_input() {
    let result = diagnostic_summary("主机 Remote Play 正在使用，HTTP 403，原因 Some(\"80108b10\") (rpVersion=1.0, appReason=80108b10) private-host PIN=1234");
    assert_eq!(result["reason"], "console_in_use");
    assert_eq!(result["httpStatus"], 403);
    assert_eq!(result["applicationReason"], "80108b10");
    assert!(!result.to_string().contains("private-host"));
    assert!(!result.to_string().contains("1234"));
    assert_eq!(
        diagnostic_summary("媒体呈现持续停滞超过 10 秒")["reason"],
        "presentation_stalled"
    );
}

struct TestDirectory(PathBuf);
impl TestDirectory {
    fn new() -> Self {
        static ID: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "psrc-runtime-logs-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros(),
            ID.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn logger_flush_rotation_and_shutdown_preserve_records() {
    let directory = TestDirectory::new();
    let logs = RuntimeLogs::open(directory.0.clone(), 900, 3).unwrap();
    std::fs::write(directory.0.join("user-note.txt"), "keep").unwrap();
    for i in 0..40 {
        logs.record("test", "test", json!({"index":i}));
    }
    logs.sync(true).unwrap();
    let files: Vec<_> = std::fs::read_dir(&directory.0)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    assert_eq!(files.len(), 3);
    assert_eq!(logs.status().io_failures, 0);
    assert_eq!(logs.status().dropped_records, 0);
    assert!(directory.0.join("user-note.txt").is_file());
    let mut rows: Vec<Value> = files
        .iter()
        .flat_map(|p| {
            std::fs::read_to_string(p)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
    rows.sort_by_key(|row| row["seq"].as_u64().unwrap());
    assert!(rows
        .windows(2)
        .all(|pair| pair[1]["seq"].as_u64().unwrap() == pair[0]["seq"].as_u64().unwrap() + 1));
    assert!(rows
        .iter()
        .all(|row| row["runId"].as_str().is_some() && row["schemaVersion"] == 1));
    assert!(rows.iter().any(|row| row["payload"]["index"] == 39));
    assert_eq!(rows.last().unwrap()["event"], "trace.checkpoint");
}

#[test]
fn queue_pressure_is_bounded_and_counted() {
    let directory = TestDirectory::new();
    let (rows, _receiver) = mpsc::sync_channel(1);
    let (control, _commands) = mpsc::channel();
    let logs = RuntimeLogs {
        rows,
        control,
        directory: directory.0.clone(),
        health: Arc::new(Health::default()),
        path: Arc::new(Mutex::new(PathBuf::new())),
        start: Instant::now(),
    };
    logs.record("test", "test", json!({}));
    logs.record("test", "test", json!({}));
    logs.record("test", "test", json!({"large":"x".repeat(MAX_ROW_BYTES)}));
    assert_eq!(logs.status().dropped_records, 2);
}

#[test]
fn event_projection_preserves_diagnostics_and_removes_private_input() {
    let mut snapshot =
        serde_json::to_value(crate::mods::session::player::PlaybackSnapshot::default()).unwrap();
    snapshot["keyboardText"] = json!("private keyboard content");
    snapshot["hostId"] = json!("private-host-id");
    snapshot["error"] = json!("https://example.test/?code=private-token");
    snapshot["config"]["inputDeviceId"] = json!("private-device-id");
    let projected = projection::project("playbackUpdated", &snapshot).unwrap();
    let text = projected.to_string();
    assert!(!text.contains("private"));
    assert_eq!(projected["keyboardOpen"], true);
    assert_eq!(projected["hasError"], true);
    assert_eq!(projected["statistics"]["cpuPixelCopies"], 0);
    let account = projection::project(
        "accountUpdated",
        &json!({"signedIn":true,
        "accountId":"private-account", "accessToken":"private-token", "authorizing":false}),
    )
    .unwrap();
    assert_eq!(account["signedIn"], true);
    assert!(!account.to_string().contains("private"));
    let pairing = projection::project(
        "remotePairingUpdated",
        &json!({"stage":"failed", "hostId":"private-host", "message":"private-token"}),
    )
    .unwrap();
    assert_eq!(pairing["stage"], "failed");
    assert_eq!(pairing["hasError"], true);
    assert!(!pairing.to_string().contains("private"));
    assert!(frontend("private-token").is_err());
}

#[test]
fn fault_summary_preserves_categories_and_numeric_status_only() {
    let error = crate::error::AppError::RegistrationRejected {
        status_code: 403,
        application_reason: Some("private-token".into()),
        message: "private PIN=12345678".into(),
    };
    let value = failure_summary(&error);
    assert_eq!(value["statusCode"], 403);
    assert!(!value.to_string().contains("private"));
    assert_eq!(
        failure_category("audio_route: private-device-name"),
        "audio"
    );
    assert_eq!(failure_category("microphone_permission"), "microphone");
    assert_eq!(
        failure_category("连接超时：private-host-address"),
        "timeout"
    );
}
