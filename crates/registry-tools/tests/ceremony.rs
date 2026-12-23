#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[test]
fn ceremony_confirms_and_passes_only_the_seed_to_wrangler_stdin() {
    run_script("test-registry-ceremony.sh", false);
}

#[test]
fn publish_keys_accepts_a_real_signature_and_refuses_expired_and_tampered_lists() {
    run_script("test-registry-deploy.sh", true);
}

fn run_script(name: &str, binary_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(dir.path().canonicalize().unwrap().ancestors().all(|path| {
        fs::symlink_metadata(path.join(".git"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    }));
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts")
        .join(name);
    let binary = Path::new(env!("CARGO_BIN_EXE_registry-tools"));
    let args = if binary_first {
        [binary, dir.path()]
    } else {
        [dir.path(), binary]
    };
    let output = Command::new("sh").arg(script).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
