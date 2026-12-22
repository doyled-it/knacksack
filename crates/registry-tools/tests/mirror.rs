#![cfg(unix)]

mod common;

use std::{
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use common::{fixture, mirror_keys, mirror_meta, scratch};
use knacksack_index::registry::Timestamp;

#[test]
#[ignore = "run sh scripts/test-registry-mirror.sh with jq installed"]
fn mirror_records_verified_warnings_and_leaves_existing_files_on_failure() {
    let dir = scratch();
    let tools = env!("CARGO_BIN_EXE_registry-tools");
    let current = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let time = |hours: i64| {
        Timestamp::from_unix_seconds(current.as_secs() as i64 + hours * 3600)
            .unwrap()
            .to_string()
    };
    let (_, public) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    fs::write(
        dir.path().join("pinned-roots.txt"),
        format!("root:{public}\n"),
    )
    .unwrap();
    let start = time(-48);
    let end = time(24 * 90);
    let windows = [(12, "z", start.as_str(), end.as_str())];
    mirror_keys(dir.path(), "keys.json", 2, &end, &windows);
    mirror_keys(dir.path(), "older-keys.json", 1, &end, &windows);

    for (name, serial, age, expiry) in [
        ("healthy", 7, 1, 45),
        ("expiring", 8, 1, 10),
        ("stale", 9, 31, 15),
        ("keys-regressed", 10, 1, 45),
        ("regressed", 6, 2, 45),
    ] {
        mirror_meta(
            dir.path(),
            &format!("{name}.json"),
            serial,
            &time(-age),
            &time(expiry),
        );
    }
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-registry-mirror.sh");
    let output = Command::new("sh")
        .arg(script)
        .arg(dir.path())
        .arg(tools)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
}
