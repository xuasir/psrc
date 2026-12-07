use psengine_crypto::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixtures {
    vectors: Vec<Vector>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vector {
    profile: String,
    pin: u32,
    ambassador: String,
    account_id: String,
    online_id: String,
    payload: String,
    counter: u64,
    iv: String,
    plaintext: String,
    ciphertext: String,
}

fn decode(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn all_profiles_match_reference_payload_iv_and_cfb_vectors() {
    let fixtures: Fixtures =
        serde_json::from_str(include_str!("vectors/registration.json")).unwrap();
    for vector in fixtures.vectors {
        let family = match vector.profile.as_str() {
            "ps4V8" | "ps4V9" => RegistrationCipherFamily::Ps4Legacy,
            "ps4V10" => RegistrationCipherFamily::Ps4Modern,
            "ps5V1" => RegistrationCipherFamily::Ps5,
            _ => panic!("profile"),
        };
        let cipher = RegistrationCipher::from_seed(
            family,
            decode(&vector.ambassador).try_into().unwrap(),
            vector.pin,
        )
        .unwrap();
        assert_eq!(
            cipher.iv(vector.counter).to_vec(),
            decode(&vector.iv),
            "{} IV",
            vector.profile
        );
        assert_eq!(
            cipher.encrypt(vector.counter, &decode(&vector.plaintext)),
            decode(&vector.ciphertext),
            "{} CFB",
            vector.profile
        );
        assert_eq!(
            &*cipher.decrypt(vector.counter, &decode(&vector.ciphertext)),
            &decode(&vector.plaintext)
        );
        let inner = if !vector.online_id.is_empty() {
            format!(
                "Client-Type: Windows\r\nNp-Online-Id: {}\r\n",
                vector.online_id
            )
        } else {
            assert_eq!(decode(&vector.account_id), vec![1, 2, 3, 4, 5, 6, 7, 8]);
            let client = if family == RegistrationCipherFamily::Ps4Legacy {
                "Windows"
            } else {
                "dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f"
            };
            format!("Client-Type: {client}\r\nNp-AccountId: AQIDBAUGBwg=\r\n")
        };
        assert_eq!(
            cipher.request_payload(inner.as_bytes()),
            decode(&vector.payload),
            "{} request",
            vector.profile
        );
    }
}

#[test]
fn random_contexts_are_distinct_and_pin_bounds_are_enforced() {
    let a = RegistrationCipher::random(RegistrationCipherFamily::Ps5, 123456).unwrap();
    let b = RegistrationCipher::random(RegistrationCipherFamily::Ps5, 123456).unwrap();
    assert_ne!(a.request_payload(b"account"), b.request_payload(b"account"));
    assert!(RegistrationCipher::random(RegistrationCipherFamily::Ps5, 100_000_000).is_err());
    assert_eq!(format!("{a:?}"), "RegistrationCipher([REDACTED])");
}
