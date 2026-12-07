use psengine_crypto::{RegistrationCipherFamily, SessionCipher};
use serde::Deserialize;
#[derive(Deserialize)]
struct Fixtures {
    vectors: Vec<Vector>,
}
#[derive(Deserialize)]
struct Vector {
    profile: String,
    nonce: String,
    morning: String,
    counter: u64,
    iv: String,
    plaintext: String,
    ciphertext: String,
    auth: String,
    did: String,
    os: String,
    bitrate: String,
    codec: String,
}
fn decode(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
        .collect()
}
#[test]
fn all_session_cipher_and_control_header_fields_match_reference_vectors() {
    let fixtures: Fixtures = serde_json::from_str(include_str!("vectors/session.json")).unwrap();
    for v in fixtures.vectors {
        let family = match v.profile.as_str() {
            "ps4V8" | "ps4V9" => RegistrationCipherFamily::Ps4Legacy,
            "ps4V10" => RegistrationCipherFamily::Ps4Modern,
            _ => RegistrationCipherFamily::Ps5,
        };
        let cipher = SessionCipher::new(
            family,
            decode(&v.nonce).try_into().unwrap(),
            decode(&v.morning).try_into().unwrap(),
        );
        assert_eq!(cipher.iv(v.counter).as_slice(), decode(&v.iv));
        assert_eq!(
            cipher.encrypt(v.counter, &decode(&v.plaintext)),
            decode(&v.ciphertext)
        );
        assert_eq!(
            &*cipher.decrypt(v.counter, &decode(&v.ciphertext)),
            &decode(&v.plaintext)
        );
        assert_eq!(
            cipher.encrypt(
                0,
                &[1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0]
            ),
            decode(&v.auth)
        );
        assert_eq!(
            cipher.encrypt(1, &(0..32).collect::<Vec<u8>>()),
            decode(&v.did)
        );
        assert_eq!(cipher.encrypt(2, b"Win10.0.0\0"), decode(&v.os));
        assert_eq!(cipher.encrypt(3, &[0; 4]), decode(&v.bitrate));
        assert_eq!(cipher.encrypt(4, &[1, 0, 0, 0]), decode(&v.codec));
    }
}
