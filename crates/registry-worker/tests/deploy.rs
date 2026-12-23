#![cfg(unix)]

use std::{env, path::Path, process::Command};

#[test]
fn deployment_scripts_use_only_stubbed_remote_tools() {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-registry-deploy.sh");
    let output = Command::new("sh")
        .arg(script)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
