//! 原始 RP 会话派生的输入输出，见 docs/protocol/rpcrypt.md。
use super::*;
#[test]
fn original_auth_key_and_iv_seed_match_all_original_calls() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("../tests/vectors/rpcrypt-original.json")).unwrap();
    let mut seen = 0;
    for row in v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "auth")
    {
        let family = if row["family"] == 900 {
            RegistrationCipherFamily::Ps4Legacy
        } else {
            RegistrationCipherFamily::Ps4Modern
        };
        let c = SessionCipher::new(
            family,
            bytes(row["nonce"].as_str().unwrap()),
            bytes(row["morning"].as_str().unwrap()),
        );
        assert_eq!(
            *c.0.key,
            bytes(row["key"].as_str().unwrap()),
            "{}",
            row["test"]
        );
        assert_eq!(
            *c.0.seed,
            bytes(row["seed"].as_str().unwrap()),
            "{}",
            row["test"]
        );
        seen += 1;
    }
    assert_eq!(seen, 5);
}
