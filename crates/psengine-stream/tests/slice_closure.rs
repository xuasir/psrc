//! 非首/多切片契约与原生观察见 video.md。
use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    Codec,
};
use serde_json::Value;
fn bytes(v: &Value) -> Vec<u8> {
    v.as_str()
        .unwrap()
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn cases() -> Vec<Value> {
    serde_json::from_str::<Value>(include_str!("vectors/nonfirst-slices.json")).unwrap()["cases"]
        .as_array()
        .unwrap()
        .clone()
}
fn parser(row: &Value) -> Bitstream {
    Bitstream::new_rp_compatible(
        if row["codec"] == 0 {
            Codec::H264
        } else {
            Codec::Hevc
        },
        &bytes(&row["header"]),
    )
}
#[test]
fn native_nonfirst_slice_dependencies_and_repair_outputs() {
    let rows = cases();
    assert_eq!(rows.len(), 6);
    for row in rows {
        let p = parser(&row);
        let input = bytes(&row["input"]);
        let a = p.analyze(&input);
        assert_eq!(
            a.dependency,
            Dependency::Previous(row["reference"]["reference"].as_u64().unwrap() as u16 + 1),
            "{}",
            row["name"]
        );
        if let Some(repairs) = row["repairs"].as_array() {
            for r in repairs {
                assert_eq!(
                    p.repair(&input, &a, r["target"].as_u64().unwrap() as u16 + 1)
                        .unwrap(),
                    bytes(&r["output"])
                );
            }
        }
    }
}
#[test]
fn complete_hevc_unit_repairs_every_slice_atomically_and_preserves_auxiliary_nals() {
    let rows = cases();
    let row = rows.iter().find(|r| r["codec"] == 1).unwrap();
    let p = parser(row);
    let slice = bytes(&row["input"]);
    let aux = vec![0, 0, 0, 1, 0x46, 1, 0x50];
    let mut input = aux.clone();
    input.extend(&slice);
    input.extend(&aux);
    input.extend(&slice);
    let a = p.analyze(&input);
    assert_eq!(a.dependency, Dependency::Previous(1));
    let repaired = bytes(&row["repairs"][0]["output"]);
    let mut expected = aux.clone();
    expected.extend(&repaired);
    expected.extend(&aux);
    expected.extend(&repaired);
    assert_eq!(p.repair(&input, &a, 3).unwrap(), expected);
    assert_eq!(p.analyze(&expected).dependency, Dependency::Previous(3));
    assert!(p.repair(&input, &a, 17).is_none());
    let mut changed = input.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(p.repair(&changed, &a, 3).is_none());
    assert_eq!(&input[..aux.len()], aux);
}
#[test]
fn known_unknown_and_conflicting_vcl_slices_have_bounded_fallback() {
    let rows = cases();
    let row = &rows[0];
    let p = parser(row);
    let known = bytes(&row["input"]);
    let mut conflicting = known.clone();
    conflicting.extend(bytes(&rows[2]["input"]));
    assert_eq!(p.analyze(&conflicting).dependency, Dependency::Unknown);
    // 分区VCL与已知P片合并时，整个单元保留未知依赖。
    let mut mixed = vec![0, 0, 0, 1, 0x42, 0x80];
    mixed.extend(&known);
    assert_eq!(p.analyze(&mixed).dependency, Dependency::Unknown);
    for ty in [19, 20, 21] {
        let mut extended = vec![0, 0, 0, 1, ty, 0x80];
        extended.extend(&known);
        assert_eq!(p.analyze(&extended).dependency, Dependency::Unknown);
    }
    for n in 0..8 {
        assert_eq!(p.analyze(&known[..n]).dependency, Dependency::Unknown);
    }
    let mut repeated = Vec::new();
    for _ in 0..257 {
        repeated.extend(&known);
    }
    assert_eq!(p.analyze(&repeated).dependency, Dependency::Unknown);
}
#[test]
fn one_slice_missing_repair_target_rejects_the_whole_unit() {
    let rows = cases();
    let row = rows.iter().find(|r| r["codec"] == 1).unwrap();
    let p = parser(row);
    // 显式RPS只有两个负向位置，第一项used；目标距离3只存在于另一片。
    assert_eq!(p.frame_bits(), Some(4));
    let bits = "110100000001111110";
    let mut short = vec![0, 0, 0, 1, 2, 1];
    for chunk in bits.as_bytes().chunks(8) {
        let mut b = 0;
        for (i, &v) in chunk.iter().enumerate() {
            b |= (v - b'0') << (7 - i);
        }
        short.push(b);
    }
    let long = bytes(&row["input"]);
    assert_eq!(p.analyze(&short).dependency, Dependency::Previous(1));
    assert!(p.repair(&long, &p.analyze(&long), 3).is_some());
    let mut unit = long;
    unit.extend(short);
    let before = unit.clone();
    assert_eq!(p.analyze(&unit).dependency, Dependency::Previous(1));
    assert!(p.repair(&unit, &p.analyze(&unit), 3).is_none());
    assert_eq!(unit, before);
}
#[test]
fn replacing_sps_clears_old_configuration_on_empty_or_truncated_header() {
    for row in cases() {
        let mut p = parser(&row);
        assert!(p.frame_bits().is_some());
        p.configure(&[]);
        assert_eq!(p.frame_bits(), None);
        p.configure(&bytes(&row["header"]));
        assert!(p.frame_bits().is_some());
        p.configure(if row["codec"] == 0 {
            &[0, 0, 0, 1, 0x67]
        } else {
            &[0, 0, 0, 1, 0x42, 1]
        });
        assert_eq!(p.frame_bits(), None);
        assert_eq!(
            p.analyze(&bytes(&row["input"])).dependency,
            Dependency::Unknown
        );
    }
}
