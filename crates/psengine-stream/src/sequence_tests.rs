//! 私有媒体距离的参考全周期验证见 docs/protocol/example-conformance.md。
use crate::{distance, StreamError};
use serde_json::Value;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../tests/vectors/sequence-example.json")).unwrap()
}

#[test]
fn example_sequence16_full_cycles_match_native_comparison_digest() {
    let v = fixtures();
    for sweep in v["sweep16"].as_array().unwrap() {
        let step = sweep["step"].as_u64().unwrap() as u16;
        let mut hash = 2166136261u32;
        let mut comparisons = 0;
        for a in 0..=u16::MAX {
            let b = a.wrapping_add(step);
            let ab = distance(a, b).unwrap();
            let ba = distance(b, a).unwrap();
            for result in [ba > 0, ab > 0, ab < 0, ba < 0] {
                hash = (hash ^ u32::from(result)).wrapping_mul(16777619);
                comparisons += 1;
            }
        }
        assert_eq!(comparisons, sweep["comparisons"].as_u64().unwrap());
        assert_eq!(hash, sweep["fnv32"].as_u64().unwrap() as u32);
    }
}

#[test]
fn example_sequence16_edges_include_equal_wrap_and_half_interval() {
    let v = fixtures();
    let rows = v["cases"].as_array().unwrap();
    assert_eq!(rows.len(), 49);
    for row in rows {
        let a = row["a"].as_u64().unwrap() as u16;
        let b = row["b"].as_u64().unwrap() as u16;
        let result = distance(a, b);
        if a.wrapping_sub(b) == 0x8000 {
            assert!(matches!(result, Err(StreamError::Ambiguous)), "{a}/{b}");
        } else {
            let d = result.unwrap();
            assert_eq!(d < 0, row["lt"].as_bool().unwrap(), "{a}/{b}");
            assert_eq!(d > 0, row["gt"].as_bool().unwrap(), "{a}/{b}");
            assert_eq!(d == 0, a == b);
        }
    }
}
