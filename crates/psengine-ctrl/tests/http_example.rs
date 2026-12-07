//! example 运行输入与 HTTP 字段规格见 docs/protocol/example-conformance.md。
use psengine_ctrl::parse_session_response_envelope_from_header_text;
use serde_json::Value;

fn check_group(group: &str) {
    let fixtures: Value = serde_json::from_str(include_str!("vectors/http-example.json")).unwrap();
    assert_eq!(fixtures["cases"].as_array().unwrap().len(), 62);
    let mut mismatches = Vec::new();
    let mut seen = 0;
    for row in fixtures["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["group"] == group)
    {
        seen += 1;
        let result =
            parse_session_response_envelope_from_header_text(row["input"].as_str().unwrap());
        let expected = row["control_accept"].as_bool().unwrap();
        if result.is_ok() != expected {
            mismatches.push(format!(
                "{}: expected accept={expected}, actual={result:?}",
                row["name"]
            ));
            continue;
        }
        if let Ok(envelope) = result {
            assert_eq!(envelope.status_code, 200, "{}", row["name"]);

            assert_eq!(
                envelope.rp_nonce.as_deref(),
                Some("AAECAwQFBgcICQoLDA0ODw=="),
                "{}",
                row["name"]
            );
            assert_eq!(
                envelope.rp_version.as_deref(),
                Some("1.0"),
                "{}",
                row["name"]
            );
        }
    }
    assert!(seen > 0, "missing group {group}");
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

macro_rules! group_test {
    ($name:ident, $group:literal) => {
        #[test]
        fn $name() {
            check_group($group);
        }
    };
}
group_test!(example_http_legal_tokens, "tokens");
group_test!(example_http_ows_and_identical_duplicates, "ows");
group_test!(example_http_conflicting_duplicate, "duplicate");
group_test!(example_http_field_whitespace, "field_whitespace");
group_test!(example_http_value_controls, "value_controls");
group_test!(example_http_boundaries, "boundary");
