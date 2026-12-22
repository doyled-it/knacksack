#![cfg(unix)]

mod common;

use std::{path::Path, process::Command};

use common::{fixture, scratch};

#[test]
fn ceremony_confirms_and_passes_only_the_seed_to_wrangler_stdin() {
    let dir = scratch();
    for (index, id) in [
        "staging-root",
        "staging-online-1",
        "staging-online-2",
        "staging-online-4",
        "staging-operator-primary",
        "staging-operator-backup",
        "staging-operator-custodian",
        "production-root",
        "production-online-1",
        "production-operator-primary",
        "production-operator-backup",
        "production-operator-custodian",
    ]
    .into_iter()
    .enumerate()
    {
        fixture(dir.path(), id, u8::try_from(index + 20).unwrap());
    }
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
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
