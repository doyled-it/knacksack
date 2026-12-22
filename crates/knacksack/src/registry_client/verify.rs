use semver::Version;

use crate::registry::{KeysFile, Meta, Timestamp};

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
    meta.verify(keys, now, state.meta_serial)?;
    let minimum = meta.minimum_client()?;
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
