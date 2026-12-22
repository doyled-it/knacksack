use registry_service::traits::{Ed25519Signer, Signer};
use registry_worker::signer::{SecretSigner, SignerError};

#[test]
fn decodes_a_base64_seed_and_delegates_signing() {
    let encoded = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
    let signer = SecretSigner::from_base64("online", encoded).unwrap();
    let reference = Ed25519Signer::new("online", &[7; 32]);
    assert_eq!(signer.key_id(), "online");
    assert_eq!(signer.public_key(), reference.public_key());
    assert_eq!(
        signer.sign(b"test message"),
        reference.sign(b"test message")
    );
    assert!(!format!("{signer:?}").contains(encoded));
    assert!(!format!("{signer:?}").contains("7, 7, 7"));
}

#[test]
fn malformed_and_short_seeds_never_appear_in_diagnostics() {
    for (seed, expected) in [
        ("invalid-secret!", SignerError::InvalidBase64),
        ("c2hvcnQ=", SignerError::WrongLength),
    ] {
        let error = SecretSigner::from_base64("online", seed).unwrap_err();
        assert_eq!(error, expected);
        assert!(!format!("{error:?}").contains(seed));
        assert!(!error.to_string().contains(seed));
    }
}
