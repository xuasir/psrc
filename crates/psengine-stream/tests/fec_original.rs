//! 全部原始 FEC 参数与擦除结果见 docs/protocol/example-conformance.md。
use psengine_stream::{fec, StreamError};
use serde_json::Value;
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/fec-original.json")).unwrap()
}
fn shards(row: &Value) -> Vec<Option<Vec<u8>>> {
    let size = row["size"].as_u64().unwrap() as usize;
    let mut shards: Vec<_> = hex(row["input"].as_str().unwrap())
        .chunks(size)
        .map(|s| Some(s.to_vec()))
        .collect();
    for i in row["erased"].as_array().unwrap() {
        shards[i.as_u64().unwrap() as usize] = None;
    }
    shards
}
#[test]
fn original_all_64_fec_datasets_and_erasure_combinations() {
    let v = vectors();
    let rows: Vec<_> = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "fec")
        .collect();
    assert_eq!(rows.len(), 64);
    for row in rows {
        let k = row["k"].as_u64().unwrap() as usize;
        let mut data = shards(row);
        assert_eq!(data.len(), k + row["m"].as_u64().unwrap() as usize);
        let missing = data[..k].iter().filter(|s| s.is_none()).count();
        assert_eq!(
            fec::recover(&mut data, k, 64 * 1024 * 1024).unwrap(),
            missing,
            "{}",
            row["test"]
        );
        let recovered: Vec<_> = data[..k]
            .iter()
            .flat_map(|s| s.as_ref().unwrap().iter().copied())
            .collect();
        assert_eq!(
            recovered,
            hex(row["sources"].as_str().unwrap()),
            "{}",
            row["test"]
        );
    }
}
#[test]
fn original_fec_recovery_failure_is_atomic_for_budget_missing_and_layout() {
    let v = vectors();
    let row = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["kind"] == "fec"
                && r["erased"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e.as_u64().unwrap() < r["k"].as_u64().unwrap())
        })
        .unwrap();
    let k = row["k"].as_u64().unwrap() as usize;
    let mut data = shards(row);
    let before = data.clone();
    assert!(matches!(
        fec::recover(&mut data, k, 0),
        Err(StreamError::Budget(_))
    ));
    assert_eq!(data, before);
    for s in &mut data[k..] {
        *s = None;
    }
    let before = data.clone();
    assert!(matches!(
        fec::recover(&mut data, k, 64 * 1024 * 1024),
        Err(StreamError::Insufficient)
    ));
    assert_eq!(data, before);
    let mut data = shards(row);
    data.iter_mut().find_map(Option::as_mut).unwrap().pop();
    let before = data.clone();
    assert!(matches!(
        fec::recover(&mut data, k, 64 * 1024 * 1024),
        Err(StreamError::Invalid(_))
    ));
    assert_eq!(data, before);
}
