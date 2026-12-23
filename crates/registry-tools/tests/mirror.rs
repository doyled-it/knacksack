#![cfg(unix)]

mod common;

use std::{
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use common::{fixture, mirror_keys, mirror_meta, scratch};
use knacksack_index::registry::{Snapshot, Timestamp};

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
    let switches_at = time(24 * 60);
    let boundary_end = time(24 * 30);
    let short_end = time(24);
    let windows = [(12, "z", start.as_str(), end.as_str())];
    let later = (13, "later", start.as_str(), switches_at.as_str());
    let boundary = (12, "z", start.as_str(), boundary_end.as_str());
    let short = (12, "z", start.as_str(), short_end.as_str());
    mirror_keys(
        dir.path(),
        "boundary-keys.json",
        3,
        &end,
        &[boundary, later],
    );
    mirror_keys(dir.path(), "rotating-keys.json", 4, &end, &[short, later]);
    mirror_keys(dir.path(), "keys.json", 2, &end, &windows);
    mirror_keys(dir.path(), "older-keys.json", 1, &end, &windows);

    for (name, serial, age, expiry) in [
        ("healthy", 7, 1, 45),
        ("expiring", 8, 1, 10),
        ("stale", 9, 31, 15),
        ("keys-regressed", 10, 1, 45),
        ("regressed", 6, 2, 45),
        ("retry", 10, 1, 45),
        ("signer-boundary", 11, 1, 45),
        ("signer-ending", 12, 1, 45),
        ("signer-switched", 13, 1, 45),
    ] {
        mirror_meta(
            dir.path(),
            &format!("{name}.json"),
            serial,
            &time(-age),
            &time(expiry),
        );
    }
    let switched = dir.path().join("signer-switched.json");
    let meta = serde_json::from_slice(&fs::read(switched).unwrap()).unwrap();
    common::write_signed_meta_with_key(dir.path(), "signer-switched.json", meta, "later", 13);

    let (snapshot, digest) =
        Snapshot::build(&[("v1/p/example/example.jsonl".into(), b"new record".to_vec())]).unwrap();
    fs::write(dir.path().join("retry-snapshot.json"), snapshot).unwrap();
    let mut retry: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("retry.json")).unwrap()).unwrap();
    retry["snapshot_digest"] = serde_json::to_value(digest).unwrap();
    common::write_signed_meta(dir.path(), "retry.json", retry);

    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-registry-mirror.sh");
    let output = Command::new("sh")
        .arg(script)
        .arg(dir.path())
        .arg(tools)
        .arg(time(0))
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
