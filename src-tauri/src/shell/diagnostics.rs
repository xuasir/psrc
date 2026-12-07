use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
};
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    at: String,
    operation: String,
    result: String,
    duration_ms: u64,
}
fn log() -> &'static Mutex<VecDeque<Entry>> {
    static LOG: OnceLock<Mutex<VecDeque<Entry>>> = OnceLock::new();
    LOG.get_or_init(|| Mutex::new(VecDeque::new()))
}
pub fn record(operation: String, result: String, duration_ms: u64) {
    let mut entries = log().lock().unwrap_or_else(|e| e.into_inner());
    if entries.len() == 256 {
        entries.pop_front();
    }
    entries.push_back(Entry {
        at: chrono::Utc::now().to_rfc3339(),
        operation,
        result,
        duration_ms,
    });
}
pub fn snapshot() -> Vec<Entry> {
    log()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect()
}
