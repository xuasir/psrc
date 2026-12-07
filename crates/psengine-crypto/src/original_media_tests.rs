//! GK 原始算法材料及分段/4GiB/轮换数据，见 docs/protocol/gkcrypt.md。
use super::*;
use crate::{MediaKeyExchange, PeerKeyAuthentication};
use serde_json::Value;
fn vectors() -> Value {
    serde_json::from_str(include_str!("../tests/vectors/gkcrypt-original.json")).unwrap()
}
fn hex(s: &Value) -> Vec<u8> {
    s.as_str()
        .unwrap()
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn fixed(v: &Value) -> [u8; 16] {
    hex(v).try_into().unwrap()
}
fn raw(key: [u8; 16], iv: [u8; 16]) -> MediaCipher {
    MediaCipher {
        aes: Aes128::new((&key).into()),
        iv: Zeroizing::new(iv),
        gmac_base: fold_hash(&key, &iv),
    }
}
#[test]
fn original_gk_material_stream_and_both_xor_operations() {
    let v = vectors();
    let mut count = 0;
    for row in v["events"].as_array().unwrap() {
        match row["kind"].as_str().unwrap() {
            "derive" => {
                let (key, iv) = derive_material(
                    row["index"].as_u64().unwrap() as u8,
                    &fixed(&row["handshake"]),
                    &hex(&row["shared"]).try_into().unwrap(),
                );
                assert_eq!(*key, fixed(&row["key"]));
                assert_eq!(*iv, fixed(&row["iv"]));
                count += 1;
            }
            "stream" | "xor" => {
                let c = raw(fixed(&row["key"]), fixed(&row["iv"]));
                let expected = hex(&row["output"]);
                let mut data = if row["kind"] == "stream" {
                    vec![0; expected.len()]
                } else {
                    hex(&row["input"])
                };
                c.apply_at(row["position"].as_u64().unwrap(), &mut data)
                    .unwrap();
                assert_eq!(data, expected, "{}", row["test"]);
                count += 1;
            }
            _ => (),
        }
    }
    assert_eq!(count, 10);
}
#[test]
fn original_gmac_direct_keys_split_packets_and_refresh_boundary() {
    let v = vectors();
    let mut count = 0;
    for row in v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "gmac")
    {
        let c = raw(fixed(&row["key"]), fixed(&row["iv"]));
        let nonce = c.nonce(row["position"].as_u64().unwrap() / 16);
        assert_eq!(
            authenticate(&fixed(&row["key"]), &nonce, &hex(&row["input"]))
                .unwrap()
                .to_vec(),
            hex(&row["output"]),
            "{}",
            row["test"]
        );
        count += 1;
    }
    assert_eq!(count, 5);
    let derive = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "derive" && r["index"] == 3)
        .unwrap();
    let c = MediaCipher::new(
        MediaDirection::HostToClient,
        &fixed(&derive["handshake"]),
        &hex(&derive["shared"]).try_into().unwrap(),
    );
    let row = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["test"] == "gkcrypt/gmac_multiple_of_key_refresh" && r["kind"] == "gmac")
        .unwrap();
    assert_eq!(
        c.gmac_at(row["position"].as_u64().unwrap(), &hex(&row["input"]))
            .unwrap()
            .to_vec(),
        hex(&row["output"])
    );
}
#[test]
fn original_gmac_key_generation_matches_first_refresh() {
    let v = vectors();
    let row = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "gmac_key")
        .unwrap();
    let mut c = raw(fixed(&row["key"]), fixed(&row["iv"]));
    c.gmac_base = Zeroizing::new(fixed(&row["key"]));
    let position = row["index"].as_u64().unwrap() * 45000 + 1;
    assert_eq!(*c.gmac_key(position), fixed(&row["output"]));
}
#[test]
fn original_ecdh_private_public_signature_and_shared_secret() {
    let v = vectors();
    let rows = v["events"].as_array().unwrap();
    let private = rows.iter().find(|r| r["kind"] == "private").unwrap();
    let public = rows.iter().find(|r| r["kind"] == "public").unwrap();
    let shared = rows.iter().find(|r| r["kind"] == "shared").unwrap();
    let exchange =
        MediaKeyExchange::from_private_key(&hex(&private["private"]).try_into().unwrap()).unwrap();
    let offer = exchange.offer(&fixed(&public["handshake"]));
    assert_eq!(offer.public_key.to_vec(), hex(&public["public"]));
    assert_eq!(offer.public_key.to_vec(), hex(&private["public"]));
    assert_eq!(offer.authentication.to_vec(), hex(&public["signature"]));
    let result = exchange
        .derive_shared(
            &hex(&shared["peer"]),
            &hex(&shared["signature"]),
            &fixed(&shared["handshake"]),
            PeerKeyAuthentication::HandshakeAccepted,
        )
        .unwrap();
    assert_eq!(result.to_vec(), hex(&shared["output"]));
}
