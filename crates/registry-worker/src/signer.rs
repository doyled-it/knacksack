use std::fmt;

use base64::{Engine, engine::general_purpose::STANDARD};
use registry_service::traits::{Ed25519Signer, Signer};

pub struct SecretSigner(Ed25519Signer);

impl SecretSigner {
    pub fn from_base64(key_id: impl Into<String>, seed_b64: &str) -> Result<Self, SignerError> {
        let mut seed = Vec::new();
        let result = STANDARD
            .decode_vec(seed_b64.trim_ascii(), &mut seed)
            .map_err(|_| SignerError::InvalidBase64)
            .and_then(|()| {
                let bytes: &[u8; 32] = seed
                    .as_slice()
                    .try_into()
                    .map_err(|_| SignerError::WrongLength)?;
                Ok(Self(Ed25519Signer::new(key_id, bytes)))
            });
        seed.fill(0);
        std::hint::black_box(&seed);
        result
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.0.public_key()
    }
}

impl Signer for SecretSigner {
    fn key_id(&self) -> &str {
        self.0.key_id()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.0.sign(message)
    }
}

impl fmt::Debug for SecretSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretSigner").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignerError {
    InvalidBase64,
    WrongLength,
}

impl fmt::Display for SignerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidBase64 => "The signing seed must be valid base64.",
            Self::WrongLength => "The signing seed must decode to exactly 32 bytes.",
        })
    }
}

impl std::error::Error for SignerError {}
