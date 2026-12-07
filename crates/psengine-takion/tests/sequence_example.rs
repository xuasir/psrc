//! 32 位参考比较与半区间策略见 docs/protocol/example-conformance.md。
use psengine_takion::{reliable::sequence_order, TakionError};
use std::cmp::Ordering;

#[test]
fn example_sequence32_reference_edges_and_half_interval() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("vectors/sequence-example.json")).unwrap();
    let rows = v["cases"].as_array().unwrap();
    assert_eq!(rows.len(), 49);
    for row in rows {
        let a = row["a"].as_u64().unwrap() as u32;
        let b = row["b"].as_u64().unwrap() as u32;
        let result = sequence_order(a, b);
        if a.wrapping_sub(b) == 0x8000_0000 {
            assert!(
                matches!(result, Err(TakionError::AmbiguousSequence)),
                "{a}/{b}"
            );
        } else {
            let order = result.unwrap();
            assert_eq!(
                order == Ordering::Less,
                row["lt"].as_bool().unwrap(),
                "{a}/{b}"
            );
            assert_eq!(
                order == Ordering::Greater,
                row["gt"].as_bool().unwrap(),
                "{a}/{b}"
            );
            assert_eq!(order == Ordering::Equal, a == b);
        }
    }
}
