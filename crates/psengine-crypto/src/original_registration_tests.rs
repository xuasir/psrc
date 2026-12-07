//! 原始注册选择器、IV和CFB数据见 docs/protocol/rpcrypt.md。
use super::*;
use serde_json::Value;
fn vectors() -> Value {
    serde_json::from_str(include_str!("../tests/vectors/rpcrypt-original.json")).unwrap()
}
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn family(v: &Value) -> RegistrationCipherFamily {
    match v.as_u64().unwrap() {
        900 => RegistrationCipherFamily::Ps4Legacy,
        1000 => RegistrationCipherFamily::Ps4Modern,
        1000100 => RegistrationCipherFamily::Ps5,
        _ => panic!("family"),
    }
}
fn fixed(s: &Value) -> [u8; 16] {
    hex(s.as_str().unwrap()).try_into().unwrap()
}
#[test]
fn original_registration_selectors_pins_and_all_64_observations() {
    for row in vectors()["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "registration")
    {
        let mut prefix = [b'A'; 480];
        prefix[0x18d] = (prefix[0x18d] & 0xe0) | row["selector"].as_u64().unwrap() as u8;
        let c = RegistrationCipher::from_seed_with_prefix(
            family(&row["family"]),
            fixed(&row["seed"]),
            row["pin"].as_u64().unwrap() as u32,
            prefix,
        )
        .unwrap();
        assert_eq!(*c.key, fixed(&row["key"]), "{}", row["test"]);
        assert_eq!(*c.seed, fixed(&row["seed"]));
    }
    let v: Value =
        serde_json::from_str(include_str!("../tests/vectors/registration-selectors.json")).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), 64);
    for row in v["rows"].as_array().unwrap() {
        let sel = row["selector"].as_u64().unwrap() as u8;
        let mut prefix = [b'A'; 480];
        prefix[0] = (prefix[0] & 7) | (sel << 3);
        prefix[0x18d] = (prefix[0x18d] & 0xe0) | sel;
        let c =
            RegistrationCipher::from_seed_with_prefix(family(&row["family"]), [0; 16], 0, prefix)
                .unwrap();
        assert_eq!(*c.key, fixed(&row["key"]));
        let payload = c.request_payload(&[]);
        let token = fixed(&row["zero_token"]);
        assert_eq!(&payload[0xc7..0xcf], &token[8..]);
        assert_eq!(&payload[0x191..0x199], &token[..8]);
        for i in 0..480 {
            if !(0xc7..0xcf).contains(&i) && !(0x191..0x199).contains(&i) {
                assert_eq!(payload[i], prefix[i]);
            }
        }
    }
}
#[test]
fn original_rp_iv_repeated_counters_and_independent_cfb_operations() {
    for row in vectors()["events"].as_array().unwrap() {
        let kind = row["kind"].as_str().unwrap();
        if !matches!(kind, "iv" | "encrypt" | "decrypt") {
            continue;
        }
        let c = RegistrationCipher {
            family: family(&row["family"]),
            seed: Zeroizing::new(fixed(&row["seed"])),
            key: Zeroizing::new(fixed(&row["key"])),
            remote_token: None,
            prefix: [b'A'; 480],
        };
        let count = row["counter"].as_u64().unwrap();
        let expected = hex(row["output"].as_str().unwrap());
        let actual = if kind == "iv" {
            c.iv(count).to_vec()
        } else {
            let input = hex(row["input"].as_str().unwrap());
            if kind == "encrypt" {
                c.encrypt(count, &input)
            } else {
                c.decrypt(count, &input).to_vec()
            }
        };
        assert_eq!(actual, expected, "{}", row["test"]);
    }
}
#[test]
fn original_legacy_registration_token_pin_and_full_online_id_payload() {
    let v: Value =
        serde_json::from_str(include_str!("../tests/vectors/regist-original.json")).unwrap();
    for row in v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] != "coverage")
    {
        let pin = row["pin"].as_u64().unwrap_or(0) as u32;
        let c = RegistrationCipher::from_seed(
            RegistrationCipherFamily::Ps4Legacy,
            fixed(&row["seed"]),
            pin,
        )
        .unwrap();
        match row["kind"].as_str().unwrap() {
            "token" => assert_eq!(
                &c.request_payload(&[])[0x11c..0x12c],
                hex(row["output"].as_str().unwrap())
            ),
            "registration" => assert_eq!(*c.key, fixed(&row["key"])),
            "payload" => {
                let online = String::from_utf8(hex(row["online"].as_str().unwrap())).unwrap();
                let inner = format!("Client-Type: Windows\r\nNp-Online-Id: {online}\r\n");
                assert_eq!(
                    c.request_payload(inner.as_bytes()),
                    hex(row["output"].as_str().unwrap())
                );
            }
            _ => unreachable!(),
        }
    }
}
