use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use tempfile::TempDir;

pub fn scratch() -> TempDir {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    fs::create_dir_all(&target).unwrap();
    tempfile::tempdir_in(target).unwrap()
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
    fs::write(dir.join(format!("{id}.pub")), &public).unwrap();
    (seed, public)
}
