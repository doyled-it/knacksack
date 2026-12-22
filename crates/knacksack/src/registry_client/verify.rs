use semver::Version;

use crate::registry::{KeysFile, Meta, Timestamp, decode_public_key, verifies_signature};

use super::{ClientError, RegistryConfig, state::State};

pub(super) fn keys(
    bytes: &[u8],
    config: &RegistryConfig,
    state: &State,
    now: Timestamp,
) -> Result<KeysFile, ClientError> {
    let keys = KeysFile::parse(text(bytes)?)?;
    keys.verify(
        config.root_key(&keys.signature.key_id),
        now,
        state.keys_serial,
    )
    .map_err(|error| ClientError::invalid(error.to_string()))?;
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
    let key = decode_public_key(&key.public)
        .ok_or_else(|| ClientError::invalid("invalid registry online public key"))?;
    if !verifies_signature(&key, &meta.signature.value, &meta.signed_message()) {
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
