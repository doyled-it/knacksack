#![cfg(unix)]

use std::{
    fs,
    future::Future,
    path::Path,
    pin::pin,
    process::{Command, Output},
    task::{Context, Poll, Waker},
};

use knacksack_index::registry::{KeysFile, Timestamp};
use registry_service::{
    config::ServiceConfig,
    operator::{OperatorRequest, authorize_operator},
    state::MemoryState,
    traits::Clock,
};
mod common;

use common::{fixture, scratch};

const NOW: &str = "2026-01-01T00:00:00Z";
const EXPIRES: &str = "2026-06-30T00:00:00Z";
const ONLINE_END: &str = "2026-05-01T00:00:00Z";

struct TestClock;

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        NOW.parse().unwrap()
    }
}

fn authorize(request: &OperatorRequest, action: &str, cfg: &ServiceConfig) -> bool {
    let state = MemoryState::new(TestClock);
    let future = authorize_operator(request, action, cfg, &state, NOW.parse().unwrap());
    let Poll::Ready(result) = pin!(future).poll(&mut Context::from_waker(Waker::noop())) else {
        panic!("in-memory authorization should resolve immediately");
    };
    if let Err(error) = &result {
        assert_eq!(error.kind, "operator_signatures");
    }
    result.is_ok()
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_registry-tools"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn no_seed(output: &Output, seed: &str) {
    assert!(!String::from_utf8_lossy(&output.stdout).contains(seed));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(seed));
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn gen_key_refuses_git_directories_gitfiles_and_canonical_paths() {
    let dir = scratch();
    for name in ["git-directory", "git-file"] {
        let repo = dir.path().join(name);
        fs::create_dir(&repo).unwrap();
        if name == "git-directory" {
            fs::create_dir(repo.join(".git")).unwrap();
        } else {
            fs::write(repo.join(".git"), "gitdir: elsewhere\n").unwrap();
        }
        let alias = dir.path().join(format!("{name}-alias"));
        std::os::unix::fs::symlink(&repo, &alias).unwrap();
        let out = alias.join("secrets");
        let output = run(
            dir.path(),
            &[
                "gen-key",
                "--kind",
                "root",
                "--id",
                "root1",
                "--out",
                out.to_str().unwrap(),
            ],
        );
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Git work tree"));
        assert!(!out.exists());
    }
}

fn sign(dir: &Path, expires: &str, online_end: &str) -> Output {
    run(
        dir,
        &[
            "sign-keys",
            "--root-seed",
            "root.seed",
            "--root-id",
            "root",
            "--serial",
            "1",
            "--expires-at",
            expires,
            "--now",
            NOW,
            "--online",
            &format!("z:online.pub:{NOW}:{online_end}"),
            "--online",
            &format!("a:second.pub:{NOW}:{online_end}"),
            "--out",
            "keys.json",
        ],
    )
}

#[test]
fn signs_and_verifies_key_lists_and_warns_with_less_than_twenty_one_days() {
    let dir = scratch();
    let (seed, public) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    fixture(dir.path(), "second", 13);
    let signed = sign(dir.path(), EXPIRES, ONLINE_END);
    no_seed(&signed, &seed);
    success(&signed);
    let path = dir.path().join("keys.json");
    let bytes = fs::read_to_string(&path).unwrap();
    let keys = KeysFile::parse(&bytes).unwrap();
    assert_eq!(keys.serial, 1);
    assert!(
        keys.signed_message().find("key=a,").unwrap()
            < keys.signed_message().find("key=z,").unwrap()
    );
    let verify = |root: &str, now: &str| {
        let result = run(
            dir.path(),
            &[
                "verify-keys",
                "--root",
                &format!("{root}:{public}"),
                "--file",
                "keys.json",
                "--now",
                now,
            ],
        );
        no_seed(&result, &seed);
        result
    };
    let fresh = verify("root", "2026-06-09T00:00:00Z");
    success(&fresh);
    assert!(String::from_utf8_lossy(&fresh.stdout).contains("21 days left"));
    let warning = verify("root", "2026-06-09T00:00:01Z");
    assert_eq!(warning.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&warning.stderr).contains("warning"));
    assert_eq!(
        verify("root", "2026-06-30T00:00:01Z").status.code(),
        Some(1)
    );
    assert_eq!(verify("other", NOW).status.code(), Some(1));
    let mut tampered: serde_json::Value = serde_json::from_str(&bytes).unwrap();
    tampered["serial"] = 2.into();
    fs::write(path, tampered.to_string()).unwrap();
    assert_eq!(verify("root", NOW).status.code(), Some(1));
}

#[test]
fn refuses_out_of_policy_expiry_without_writing_output() {
    let dir = scratch();
    let (seed, _) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    fixture(dir.path(), "second", 13);
    for (expires, online_end) in [("2026-07-20T00:00:01Z", ONLINE_END), (ONLINE_END, EXPIRES)] {
        let rejected = sign(dir.path(), expires, online_end);
        no_seed(&rejected, &seed);
        assert_eq!(rejected.status.code(), Some(1));
        assert!(!dir.path().join("keys.json").exists());
    }
}

#[test]
fn assembles_service_requests_enforcing_distinct_two_key_signatures() {
    let dir = scratch();
    let (_, one) = fixture(dir.path(), "one", 7);
    let (_, two) = fixture(dir.path(), "two", 8);
    let body = "{ \"example\": true }\n";
    fs::write(dir.path().join("body.json"), body).unwrap();
    let mut cfg = ServiceConfig {
        operator_keys: [("one".into(), one), ("two".into(), two)].into(),
        deployment_id: "staging".into(),
        transfer_threshold: 2,
        ..ServiceConfig::default()
    };
    for action in ["transfer", "redact"] {
        for id in ["one", "two"] {
            let seed_file = format!("{id}.seed");
            let result = run(
                dir.path(),
                &[
                    "operator-sign",
                    "--seed",
                    &seed_file,
                    "--key-id",
                    id,
                    "--deployment-id",
                    "staging",
                    "--action",
                    action,
                    "--issued-at",
                    NOW,
                    "--nonce",
                    "example",
                    "--body",
                    "body.json",
                    "--out",
                    &format!("{id}.json"),
                ],
            );
            no_seed(
                &result,
                &fs::read_to_string(dir.path().join(seed_file)).unwrap(),
            );
            success(&result);
        }
        for sig_count in [1, 2] {
            let out = dir.path().join("request.json");
            let mut args = vec![
                "operator-assemble",
                "--action",
                action,
                "--issued-at",
                NOW,
                "--nonce",
                "example",
                "--body",
                "body.json",
                "--sig",
                "one.json",
                "--out",
                "request.json",
            ];
            if sig_count == 2 {
                args.extend(["--sig", "two.json"]);
            }
            success(&run(dir.path(), &args));
            let request: OperatorRequest =
                serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
            assert_eq!(request.body, body);
            for threshold in [1, 2] {
                cfg.transfer_threshold = threshold;
                assert_eq!(authorize(&request, action, &cfg), sig_count == 2);
            }
            fs::remove_file(out).unwrap();
        }
        for id in ["one.json", "two.json"] {
            fs::remove_file(dir.path().join(id)).unwrap();
        }
    }
}

#[test]
fn config_fragments_use_service_and_client_formats() {
    let dir = scratch();
    let (seed, public) = fixture(dir.path(), "root", 11);
    for (id, byte) in [("primary", 12), ("backup", 13), ("custodian", 14)] {
        fixture(dir.path(), id, byte);
    }
    let output = run(
        dir.path(),
        &[
            "config-fragment",
            "--env",
            "staging",
            "--deployment-id",
            "example-staging",
            "--root",
            "root:root.pub",
            "--operator",
            "primary:primary.pub",
            "--operator",
            "backup:backup.pub",
            "--operator",
            "custodian:custodian.pub",
        ],
    );
    no_seed(&output, &seed);
    success(&output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (service, client) = stdout.split_once("# Client registry.toml").unwrap();
    let cfg = ServiceConfig::parse(service).unwrap();
    assert_eq!(cfg.deployment_id, "example-staging");
    assert_eq!(cfg.transfer_threshold, 2);
    assert_eq!(cfg.root_keys["root"], public);
    assert_eq!(cfg.operator_keys.len(), 3);
    let pins: toml::Value = toml::from_str(client).unwrap();
    assert_eq!(pins["root_keys"][0]["key_id"].as_str(), Some("root"));
    assert_eq!(
        pins["root_keys"][0]["public"].as_str(),
        Some(public.as_str())
    );
}
