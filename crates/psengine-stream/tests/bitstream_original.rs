//! 原始码流输入与修复运行结果见 docs/protocol/example-conformance.md。
use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    Codec,
};
use serde_json::Value;
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn check(test: &str) {
    let v: Value = serde_json::from_str(include_str!("vectors/bitstream-original.json")).unwrap();
    let rows: Vec<_> = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["test"] == test)
        .collect();
    let mut parser = None;
    let mut coverage = false;
    for row in rows {
        let kind = row["kind"].as_str().unwrap();
        if kind == "coverage" {
            assert!(row["assertions"].as_u64().unwrap() > 0);
            coverage = true;
            continue;
        }
        let data = hex(row["input"].as_str().unwrap());
        if kind == "header" {
            let codec = if row["codec"] == 0 {
                Codec::H264
            } else {
                Codec::Hevc
            };
            // 原始观察验收 RP 前缀；标准 H264 图片身份使用独立字段用例。
            let p = if codec == Codec::H264 {
                Bitstream::new_rp_compatible(codec, &data)
            } else {
                Bitstream::new(codec, &data)
            };
            assert_eq!(
                p.frame_bits(),
                Some(row["bits"].as_u64().unwrap() as u8),
                "{test}"
            );
            parser = Some(p);
            continue;
        }
        let p = parser.as_ref().unwrap();
        let a = p.analyze(&data);
        if kind == "slice" {
            let expected = if row["type"] == 1 {
                Dependency::Independent
            } else {
                Dependency::Previous(row["reference"].as_u64().unwrap() as u16 + 1)
            };
            assert_eq!(a.dependency, expected, "{test}");
        } else {
            let repaired = p.repair(&data, &a, row["target"].as_u64().unwrap() as u16 + 1);
            if row["ok"] == 1 {
                assert_eq!(
                    repaired.unwrap(),
                    hex(row["output"].as_str().unwrap()),
                    "{test}: {}",
                    row["target"]
                );
            } else {
                // 原生失败会清除 used 位；Rust 的不可变输入保持原字节。
                assert!(repaired.is_none());
            }
        }
    }
    assert!(coverage);
}
#[test]
fn original_h264_sps_and_three_slices() {
    check("bitstream/bitstream_parse_h264");
}
#[test]
fn original_hevc_sps_and_three_slices() {
    check("bitstream/bitstream_parse_h265");
}
#[test]
fn original_hevc_issue213() {
    check("bitstream/bitstream_issue_213");
}
#[test]
fn original_hevc_all_nine_reference_repairs_and_failure() {
    check("bitstream/bitstream_set_ref_h265");
}
