use psengine_stream::{
    bitstream::{Bitstream, Dependency},
    fec, Codec,
};
use serde_json::Value;
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
#[test]
fn reference_cauchy_codewords_and_two_missing_sources() {
    let v: Value = serde_json::from_str(include_str!("vectors/fec.json")).unwrap();
    for c in v["cases"].as_array().unwrap() {
        let k = c["k"].as_u64().unwrap() as usize;
        let m = c["m"].as_u64().unwrap() as usize;
        let size = c["size"].as_u64().unwrap() as usize;
        let source: Vec<Vec<u8>> = hex(c["data"].as_str().unwrap())
            .chunks(size)
            .map(|s| s.to_vec())
            .collect();
        let parity = fec::encode(&source, m).unwrap();
        assert_eq!(parity.concat(), hex(c["parity"].as_str().unwrap()));
        let mut shards: Vec<_> = source.iter().chain(&parity).cloned().map(Some).collect();
        shards[0] = None;
        if m > 1 {
            shards[k - 1] = None;
        }
        assert_eq!(
            fec::recover(&mut shards, k, 64 * 1024 * 1024).unwrap(),
            if m > 1 { 2 } else { 1 }
        );
        assert_eq!(
            shards[..k]
                .iter()
                .map(|s| s.as_ref().unwrap().clone())
                .collect::<Vec<_>>()
                .concat(),
            hex(c["recovered"].as_str().unwrap())
        );
    }
}
#[test]
fn reference_sps_slice_and_hevc_repair() {
    let v: Value = serde_json::from_str(include_str!("vectors/bitstream.json")).unwrap();
    let cases = v["cases"].as_array().unwrap();
    for c in cases {
        let codec = if c["codec"] == 0 {
            Codec::H264
        } else {
            Codec::Hevc
        };
        let header = cases
            .iter()
            .find(|h| h["codec"] == c["codec"] && h["mode"] == "h")
            .unwrap();
        let parser = Bitstream::new(codec, &hex(header["data"].as_str().unwrap()));
        assert_eq!(parser.frame_bits(), Some(8));
        if c["mode"] == "h" {
            continue;
        }
        let data = hex(c["data"].as_str().unwrap());
        let a = parser.analyze(&data);
        assert_eq!(
            a.dependency,
            if c["observed"]["type"] == 1 {
                Dependency::Independent
            } else {
                Dependency::Previous(c["observed"]["reference"].as_u64().unwrap() as u16 + 1)
            },
            "{}",
            c["name"]
        );
        if let Some(target) = c["repair"].as_u64() {
            let repaired = parser.repair(&data, &a, target as u16 + 1).unwrap();
            assert_eq!(
                repaired,
                hex(c["observed"]["repaired"].as_str().unwrap()),
                "{}",
                c["name"]
            );
            assert_eq!(
                parser.analyze(&repaired).dependency,
                Dependency::Previous(target as u16 + 1)
            );
        }
    }
}
