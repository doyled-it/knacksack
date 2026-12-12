use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;

use crate::registry::{KeysFile, Meta, Timestamp};

use super::{ClientError, RegistryConfig, config::decode_key, state::State};

pub(super) fn keys(
    bytes: &[u8],
    config: &RegistryConfig,
    state: &State,
    now: Timestamp,
) -> Result<KeysFile, ClientError> {
    let keys = KeysFile::parse(text(bytes)?)?;
    let root = config.root_key(&keys.signature.key_id).ok_or_else(|| {
        ClientError::invalid("no pinned root key matches the registry keys signature")
    })?;
    if !verifies(root, &keys.signature.value, &keys.signed_message()) {
        return Err(ClientError::invalid("invalid registry root signature"));
    }
    if now > keys.expires_at {
        return Err(ClientError::invalid(format!(
            "registry keys expired at {}",
            keys.expires_at
        )));
    }
    if let Some(highest) = state.keys_serial.filter(|highest| keys.serial < *highest) {
        return Err(ClientError::invalid(format!(
            "registry keys serial {} is older than previously seen serial {highest}",
            keys.serial
        )));
    }
    Ok(keys)
}

pub(super) fn meta(
    bytes: &[u8],
    keys: &KeysFile,
    state: &State,
    now: Timestamp,
) -> Result<Meta, ClientError> {
    let meta = Meta::parse(text(bytes)?)?;
    let signer = &meta.signature.key_id;
    let key = keys.key(signer).ok_or_else(|| {
        ClientError::invalid("registry keys file does not list the metadata signing key")
    })?;
    if !keys.key_valid_at(signer, meta.generated_at) {
        return Err(ClientError::invalid(format!(
            "registry online key is not valid at {}",
            meta.generated_at
        )));
    }
    let key = decode_key(&key.public)
        .ok_or_else(|| ClientError::invalid("invalid registry online public key"))?;
    if !verifies(&key, &meta.signature.value, &meta.signed_message()) {
        return Err(ClientError::invalid("invalid registry metadata signature"));
    }
    meta.check_fresh(now, state.meta_serial)?;
    if meta.expires_at < meta.generated_at {
        return Err(ClientError::invalid(
            "registry snapshot expires before it was generated",
        ));
    }
    let minimum = Version::parse(&meta.min_client)
        .map_err(|_| ClientError::invalid("registry min_client is not a semantic version"))?;
    let client = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version is valid");
    if client.cmp_precedence(&minimum).is_lt() {
        return Err(ClientError::invalid(format!(
            "registry requires knacksack {minimum} or newer"
        )));
    }
    Ok(meta)
}

pub(super) fn text(bytes: &[u8]) -> Result<&str, ClientError> {
    std::str::from_utf8(bytes).map_err(|_| ClientError::invalid("registry file is not valid UTF-8"))
}

fn verifies(key: &VerifyingKey, value: &str, message: &str) -> bool {
    STANDARD
        .decode(value)
        .ok()
        .and_then(|bytes| Signature::from_slice(&bytes).ok())
        .is_some_and(|signature| key.verify_strict(message.as_bytes(), &signature).is_ok())
}
