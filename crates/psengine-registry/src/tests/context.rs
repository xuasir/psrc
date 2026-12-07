use super::*;

struct CapturingCrypto(Arc<Mutex<Vec<crate::LanPrepareCryptoInput>>>);
impl RegistrationCryptoProvider for CapturingCrypto {
    fn encrypt_prepare(
        &self,
        input: &crate::LanPrepareCryptoInput,
    ) -> Result<crate::LanPrepareCryptoOutput, crate::RegistrationProtocolError> {
        self.0.lock().unwrap().push(input.clone());
        crate::PlaceholderRegistrationCryptoProvider.encrypt_prepare(input)
    }
}

#[test]
fn encryption_waits_for_valid_pin_and_real_account() {
    let inputs = Arc::new(Mutex::new(vec![]));
    let engine = StatefulRegistrationEngine::simulated_with_crypto_provider(Box::new(
        CapturingCrypto(inputs.clone()),
    ));
    let mut target = draft();
    target.psn_account_id = None;
    engine
        .execute(RegistrationCommand::Prepare { draft: target })
        .unwrap();
    assert!(inputs.lock().unwrap().is_empty());
    assert!(engine
        .execute(RegistrationCommand::SubmitPin { pin: "1234".into() })
        .is_err());
    engine
        .execute(RegistrationCommand::SubmitPin {
            pin: "00123456".into(),
        })
        .unwrap();
    assert!(inputs.lock().unwrap().is_empty());
    assert!(engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "QWNjb3VudElk".into()
        })
        .is_err());
    assert!(inputs.lock().unwrap().is_empty());
    engine
        .execute(RegistrationCommand::SubmitCredentials {
            payload: "CAcGBQQDAgE=".into(),
        })
        .unwrap();
    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].pin.value(), 123456);
    assert_eq!(captured[0].counter, 0);
    assert_eq!(
        captured[0].profile,
        crate::RegistrationProtocolProfile::Ps5V1
    );
    assert!(captured[0]
        .inner_header
        .contains("Np-AccountId: CAcGBQQDAgE="));
}
