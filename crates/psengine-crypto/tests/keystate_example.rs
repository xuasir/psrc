//! 密钥位置原生轨迹与认证提交策略见 docs/protocol/example-conformance.md。
use psengine_crypto::{MediaCipher, MediaDirection, MediaKeyPosition};
use serde_json::Value;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("vectors/keystate-example.json")).unwrap()
}
fn cipher() -> MediaCipher {
    MediaCipher::new(MediaDirection::HostToClient, &[0; 16], &[1; 32])
}
fn commit_at(state: &mut MediaKeyPosition, cipher: &MediaCipher, position: u64) {
    let tag = cipher.gmac_at(position, &[]).unwrap();
    state.commit(&cipher.verify_at(position, &[], &tag).unwrap());
}

#[test]
fn example_keystate_each_reference_previous_and_readonly_candidate() {
    let v = fixtures();
    let cipher = cipher();
    for group in ["commit", "no_commit"] {
        let rows = v[group].as_array().unwrap();
        assert_eq!(rows.len(), 8);
        for row in rows {
            let previous = row["previous"].as_u64().unwrap();
            let mut state = MediaKeyPosition::default();
            commit_at(&mut state, &cipher, previous);
            assert_eq!(
                state
                    .candidate(row["low"].as_u64().unwrap() as u32)
                    .unwrap(),
                row["candidate"].as_u64().unwrap(),
                "{row}"
            );
            assert_eq!(state.committed(), previous);
        }
    }
}

#[test]
fn example_keystate_authenticated_trace_keeps_high_water_on_late_packet() {
    let v = fixtures();
    let cipher = cipher();
    let mut state = MediaKeyPosition::default();
    let mut high = 0;
    for row in v["commit"].as_array().unwrap() {
        let low = row["low"].as_u64().unwrap() as u32;
        let candidate = row["candidate"].as_u64().unwrap();
        let before = state.committed();
        let tag = cipher.gmac_at(candidate, &[1, 2, 3]).unwrap();
        let mut damaged = tag;
        damaged[0] ^= 1;
        assert!(state
            .authenticate_low(&cipher, low, &[1, 2, 3], &damaged)
            .is_err());
        assert_eq!(state.committed(), before);
        assert_eq!(
            state
                .authenticate_low(&cipher, low, &[1, 2, 3], &tag)
                .unwrap()
                .value(),
            candidate
        );
        high = high.max(row["after"].as_u64().unwrap());
        assert_eq!(state.committed(), high);
    }
    assert_eq!(high, 0x2_0000_0000);
}
