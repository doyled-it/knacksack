use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use knacksack_index::registry::{KeysFile, Meta, Snapshot};
use serde_json::json;
use tempfile::TempDir;

pub fn scratch() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    assert!(
        directory
            .path()
            .canonicalize()
            .unwrap()
            .ancestors()
            .all(|path| {
                fs::symlink_metadata(path.join(".git"))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            })
    );
    directory
}

pub fn fixture(dir: &Path, id: &str, byte: u8) -> (String, String) {
    let seed = STANDARD.encode([byte; 32]);
    let public = STANDARD.encode(
        SigningKey::from_bytes(&[byte; 32])
            .verifying_key()
            .as_bytes(),
    );
    let path = dir.join(format!("{id}.seed"));
    fs::write(&path, &seed).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(
        dir.join(format!("{id}.pub")),
        format!("ed25519-public:{public}\n"),
    )
    .unwrap();
    (seed, public)
}

#[allow(dead_code)]
pub fn mirror_meta(dir: &Path, file: &str, serial: u64, generated: &str, expires: &str) {
    let (snapshot, digest) = Snapshot::build(&[]).unwrap();
    fs::write(dir.join("snapshot.json"), snapshot).unwrap();
    let meta = json!({
        "index_version": 1,
        "serial": serial,
        "generated_at": generated,
        "expires_at": expires,
        "cooling_days": 7,
        "min_client": "0.1.0",
        "snapshot_digest": digest,
        "signature": { "key_id": "z", "value": "" },
    });
    write_signed_meta(dir, file, meta);
}

#[allow(dead_code)]
pub fn write_signed_meta(dir: &Path, file: &str, meta: serde_json::Value) {
    write_signed_meta_with_key(dir, file, meta, "z", 12);
}

#[allow(dead_code)]
pub fn write_signed_meta_with_key(
    dir: &Path,
    file: &str,
    mut meta: serde_json::Value,
    id: &str,
    key_byte: u8,
) {
    meta["signature"]["key_id"] = id.into();
    let parsed = Meta::parse(&meta.to_string()).unwrap();
    meta["signature"]["value"] = STANDARD
        .encode(
            SigningKey::from_bytes(&[key_byte; 32])
                .sign(parsed.signed_message().as_bytes())
                .to_bytes(),
        )
        .into();
    fs::write(dir.join(file), meta.to_string()).unwrap();
}

#[allow(dead_code)]
pub fn mirror_keys(
    dir: &Path,
    file: &str,
    serial: u64,
    expires: &str,
    windows: &[(u8, &str, &str, &str)],
) {
    let keys: Vec<_> = windows.iter().map(|(byte, id, start, end)| json!({
        "key_id": id,
        "public": STANDARD.encode(SigningKey::from_bytes(&[*byte; 32]).verifying_key().as_bytes()),
        "not_before": start,
        "not_after": end,
    })).collect();
    let mut list = json!({
        "v": 1,
        "serial": serial,
        "expires_at": expires,
        "keys": keys,
        "signature": { "key_id": "root", "value": "" },
    });
    let message = KeysFile::parse(&list.to_string()).unwrap().signed_message();
    list["signature"]["value"] = STANDARD
        .encode(
            SigningKey::from_bytes(&[11; 32])
                .sign(message.as_bytes())
                .to_bytes(),
        )
        .into();
    fs::write(dir.join(file), list.to_string()).unwrap();
}
