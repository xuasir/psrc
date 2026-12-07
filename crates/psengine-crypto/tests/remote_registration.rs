use psengine_crypto::*;
use serde_json::Value;
use zeroize::Zeroizing;
fn bytes(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
#[test]
fn reference_remote_registration_payloads_and_cross_block_cipher() {
    let fixture: Value =
        serde_json::from_str(include_str!("vectors/remote-registration.json")).unwrap();
    let inner=b"Client-Type: dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f\r\nNp-AccountId: AQIDBAUGBwg=\r\n";
    for case in fixture["cases"].as_array().unwrap() {
        let family = if case["family"] == "ps5" {
            RegistrationCipherFamily::Ps5
        } else {
            RegistrationCipherFamily::Ps4Modern
        };
        let secrets = RemoteRegistrationSecrets {
            data1: Zeroizing::new(bytes(&case["data1"]).try_into().unwrap()),
            data2: Zeroizing::new(bytes(&case["data2"]).try_into().unwrap()),
            custom: Zeroizing::new(bytes(&case["custom"]).try_into().unwrap()),
        };
        let cipher = RegistrationCipher::from_remote_seed(
            family,
            bytes(&case["seed"]).try_into().unwrap(),
            &secrets,
        )
        .unwrap();
        let counter = case["counter"].as_str().unwrap().parse().unwrap();
        assert_eq!(cipher.request_payload(inner), bytes(&case["payload"]));
        assert_eq!(cipher.iv(counter).to_vec(), bytes(&case["iv"]));
        assert_eq!(
            cipher.encrypt(counter, b"0123456789abcdefZ"),
            bytes(&case["ciphertext"])
        );
        assert_eq!(
            &**cipher.decrypt(counter, &bytes(&case["ciphertext"])),
            b"0123456789abcdefZ"
        );
        assert!(RegistrationCipher::from_remote_seed(
            RegistrationCipherFamily::Ps4Legacy,
            [0; 16],
            &secrets
        )
        .is_err());
    }
}
