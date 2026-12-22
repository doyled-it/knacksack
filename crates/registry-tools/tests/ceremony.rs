#![cfg(unix)]

use std::{fs, path::Path, process::Command};

#[test]
fn ceremony_confirms_and_passes_only_the_seed_to_wrangler_stdin() {
    let dir = tempfile::tempdir().unwrap();
    assert!(dir.path().canonicalize().unwrap().ancestors().all(|path| {
        fs::symlink_metadata(path.join(".git"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    }));
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-registry-ceremony.sh");
    let output = Command::new("sh")
        .arg(script)
        .arg(dir.path())
        .arg(env!("CARGO_BIN_EXE_registry-tools"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
