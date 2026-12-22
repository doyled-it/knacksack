#![cfg(unix)]

use std::{
    fs,
    future::Future,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    pin::pin,
    process::{Command, Output},
    task::{Context, Poll, Waker},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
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

fn command(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_registry-tools"));
    command
        .current_dir(dir)
        .env_remove("KS_REGISTRY_KEYS_DIR")
        .env_remove("KS_REGISTRY_TOOLS_TEST_CLOCK");
    command
}

fn run(dir: &Path, args: &[&str]) -> Output {
    command(dir)
        .env("KS_REGISTRY_TOOLS_TEST_CLOCK", "1")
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

fn rejected(output: &Output, message: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn generate(dir: &Path, path: &Path, id: &str) -> Output {
    run(
        dir,
        &["gen-key", "--id", id, "--out", path.to_str().unwrap()],
    )
}

#[test]
fn gen_key_writes_only_public_stdout_and_uses_private_modes() {
    let dir = scratch();
    let out = dir.path().join("keys");
    let result = generate(dir.path(), &out, "root1");
    success(&result);
    let seed = fs::read_to_string(out.join("root1.seed")).unwrap();
    let bytes: [u8; 32] = STANDARD.decode(seed.trim()).unwrap().try_into().unwrap();
    let public = STANDARD.encode(SigningKey::from_bytes(&bytes).verifying_key().as_bytes());
    no_seed(&result, seed.trim());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        format!("root1 {public}\n")
    );
    assert!(result.stderr.is_empty());
    assert_eq!(
        fs::read_to_string(out.join("root1.pub")).unwrap(),
        format!("ed25519-public:{public}\n")
    );
    assert_eq!(
        fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(out.join("root1.seed"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    rejected(
        &generate(dir.path(), &out, "root1"),
        "a key file already exists",
    );
    assert_eq!(fs::read_to_string(out.join("root1.seed")).unwrap(), seed);
    fs::copy(out.join("root1.seed"), out.join("existing.seed")).unwrap();
    rejected(
        &generate(dir.path(), &out, "existing"),
        "a key file already exists",
    );
    assert!(!out.join("existing.pub").exists());
    assert_eq!(fs::read_to_string(out.join("existing.seed")).unwrap(), seed);
}

#[test]
fn gen_key_refuses_git_directories_gitfiles_and_canonical_paths() {
    let dir = scratch();
    fs::create_dir(dir.path().join("neighbor")).unwrap();
    for name in ["git-directory", "git-file"] {
        let repo = dir.path().join(name);
        fs::create_dir(&repo).unwrap();
        if name == "git-directory" {
            fs::create_dir(repo.join(".git")).unwrap();
        } else {
            fs::write(repo.join(".git"), "gitdir: elsewhere\n").unwrap();
        }
        let alias = dir.path().join(format!("{name}-alias"));
        symlink(&repo, &alias).unwrap();
        for out in [
            repo.join("keys"),
            alias.join("keys"),
            dir.path().join("neighbor/..").join(name).join("keys"),
        ] {
            rejected(&generate(dir.path(), &out, "root1"), "Git work tree");
            assert!(!out.exists());
        }
    }
}

#[test]
fn gen_key_refuses_bare_git_repositories() {
    let dir = scratch();
    let result = Command::new("git")
        .current_dir(dir.path())
        .args(["init", "--bare", "bare"])
        .output()
        .unwrap();
    success(&result);
    let out = dir.path().join("bare/keys");
    rejected(&generate(dir.path(), &out, "root1"), "Git repository");
    assert!(!out.exists());
}

#[test]
fn git_probe_uses_the_checked_directory_and_ignores_inherited_git_settings() {
    let dir = scratch();
    let result = Command::new("git")
        .current_dir(dir.path())
        .args(["init", "--bare", "--template=", "bare"])
        .output()
        .unwrap();
    success(&result);
    let probe = |out: &str, git_dir: &Path| {
        command(dir.path())
            .env("GIT_DIR", git_dir)
            .args(["check-key-dir", "--out", out])
            .output()
            .unwrap()
    };
    success(&probe("outside", &dir.path().join("bare")));
    rejected(
        &probe("bare/keys", &dir.path().join("elsewhere")),
        "inside a Git repository",
    );
}

#[test]
fn git_probe_refuses_errors_but_accepts_an_absent_git_binary() {
    let dir = scratch();
    let git = dir.path().join("git");
    let probe = || {
        command(dir.path())
            .env("PATH", dir.path())
            .env("GIT_TEST_SENTINEL", "inherited")
            .args(["check-key-dir", "--out", "keys"])
            .output()
            .unwrap()
    };
    success(&probe());
    for error in [
        "fatal: detected dubious ownership",
        "fatal: invalid gitfile",
    ] {
        fs::write(
            &git,
            format!("#!/bin/sh\nprintf '%s\\n' '{error}' >&2\nexit 128\n"),
        )
        .unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
        rejected(&probe(), "Git could not decide");
    }
    fs::write(&git, "#!/bin/sh\nif [ -n \"${GIT_TEST_SENTINEL:-}\" ] || read -r line; then\n  echo 'unexpected Git probe input' >&2\nelse\n  echo 'fatal: not a git repository (or any of the parent directories): .git' >&2\nfi\nexit 128\n").unwrap();
    success(&probe());
}

#[test]
fn gen_key_refuses_accessible_directories_and_path_like_ids() {
    let dir = scratch();
    let out = dir.path().join("keys");
    fs::create_dir(&out).unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o755)).unwrap();
    rejected(&generate(dir.path(), &out, "root1"), "must be private");
    for id in ["../root", "a/b", "a\\b"] {
        rejected(&generate(dir.path(), dir.path(), id), "ASCII letters");
    }
    assert!(fs::read_dir(&out).unwrap().next().is_none());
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
            "--initial",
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
    let summary = String::from_utf8_lossy(&signed.stdout);
    assert!(summary.contains(EXPIRES) && summary.contains(ONLINE_END));
    let path = dir.path().join("keys.json");
    let bytes = fs::read_to_string(&path).unwrap();
    let keys = KeysFile::parse(&bytes).unwrap();
    assert_eq!(keys.serial, 1);
    assert!(
        keys.signed_message().find("key=a,").unwrap()
            < keys.signed_message().find("key=z,").unwrap()
    );
    let verify = |root: &str, now: &str, extra: &[&str]| {
        let mut args = vec![
            "verify-keys",
            "--root",
            &public,
            "--file",
            "keys.json",
            "--now",
            now,
        ];
        let pin = format!("{root}:{public}");
        args[2] = &pin;
        args.extend(extra);
        let result = run(dir.path(), &args);
        no_seed(&result, &seed);
        result
    };
    let fresh = verify("root", "2026-06-09T00:00:00Z", &[]);
    success(&fresh);
    assert!(String::from_utf8_lossy(&fresh.stdout).contains("21 days left"));
    let warning = verify("root", "2026-06-09T00:00:01Z", &[]);
    assert_eq!(warning.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&warning.stderr).contains("warning"));
    assert_eq!(
        verify("root", "2026-06-30T00:00:01Z", &[]).status.code(),
        Some(1)
    );
    let expired_now = "2026-06-30T00:00:01Z";
    let allowed = verify("root", expired_now, &["--allow-expired"]);
    success(&allowed);
    assert!(String::from_utf8_lossy(&allowed.stdout).contains("expired at"));
    rejected(
        &verify("other", expired_now, &["--allow-expired"]),
        "no pinned root key",
    );
    assert_eq!(verify("other", NOW, &[]).status.code(), Some(1));
    let mut tampered: serde_json::Value = serde_json::from_str(&bytes).unwrap();
    tampered["serial"] = 2.into();
    fs::write(path, tampered.to_string()).unwrap();
    rejected(
        &verify("root", expired_now, &["--allow-expired"]),
        "invalid registry root signature",
    );
}

#[test]
fn verify_meta_authenticates_the_chain_and_reports_freshness() {
    let dir = scratch();
    let (_, public) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    fixture(dir.path(), "second", 13);
    success(&sign(dir.path(), EXPIRES, ONLINE_END));
    let trusted = format!("root:{public}");
    fs::write(
        dir.path().join("pinned-roots.txt"),
        format!("# Roots\n\n{trusted}\n"),
    )
    .unwrap();

    common::mirror_meta(dir.path(), "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    common::mirror_meta(dir.path(), "previous.json", 7, NOW, "2026-01-01T00:00:00Z");
    let verify = |roots: &str, now: &str, extra: &[&str]| {
        let mut args = vec![
            "verify-meta",
            "--meta",
            "meta.json",
            "--keys",
            "keys.json",
            "--root-keys",
            roots,
            "--previous",
            "previous.json",
            "--snapshot",
            "snapshot.json",
            "--now",
            now,
        ];
        args.extend(extra);
        run(dir.path(), &args)
    };
    let output = verify("pinned-roots.txt", "2026-01-01T01:00:00Z", &["--json"]);
    success(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["serial"], 8);
    assert_eq!(report["previous_serial"], 7);
    assert_eq!(report["meta_expires_in_seconds"], 169_200);
    assert_eq!(report["generated_at_age_seconds"], 3_600);
    assert_eq!(report["keys_expires_in_days"], 179);
    assert_eq!(report["warnings"], serde_json::json!([]));
    assert!(output.stderr.is_empty());

    let output = verify(&trusted, "2026-01-02T13:00:00Z", &[]);
    assert_eq!(output.status.code(), Some(3));
    let warnings = String::from_utf8_lossy(&output.stderr);
    assert!(warnings.contains("less than 12 hours"));
    assert!(warnings.contains("older than 30 hours"));

    let output = verify(&trusted, "2026-01-03T00:00:01Z", &[]);
    rejected(&output, "expired");
    assert_eq!(output.status.code(), Some(1));

    common::mirror_meta(dir.path(), "previous.json", 9, NOW, "2026-01-01T00:00:00Z");
    let output = verify(&trusted, NOW, &[]);
    rejected(&output, "older than previously seen serial 9");
    assert_eq!(output.status.code(), Some(1));

    common::mirror_meta(dir.path(), "previous.json", 7, NOW, "2026-01-01T00:00:00Z");
    common::mirror_meta(
        dir.path(),
        "meta.json",
        8,
        "2025-12-31T23:59:59Z",
        "2026-01-03T00:00:00Z",
    );
    rejected(&verify(&trusted, NOW, &[]), "online key is not valid");
    common::mirror_meta(dir.path(), "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    fs::write(dir.path().join("snapshot.json"), "{}").unwrap();
    rejected(&verify(&trusted, NOW, &[]), "snapshot digest");

    let output = command(dir.path())
        .args([
            "verify-meta",
            "--meta",
            "meta.json",
            "--keys",
            "keys.json",
            "--root-keys",
            &trusted,
            "--now",
            NOW,
        ])
        .output()
        .unwrap();
    rejected(&output, "--now requires KS_REGISTRY_TOOLS_TEST_CLOCK=1");
}

fn verify_mirror(dir: &Path, roots: &str, now: &str, extra: &[&str]) -> Output {
    let mut args = vec![
        "verify-meta",
        "--meta",
        "meta.json",
        "--keys",
        "keys.json",
        "--root-keys",
        roots,
        "--now",
        now,
    ];
    args.extend(extra);
    run(dir, &args)
}

#[test]
fn verify_meta_rejects_keys_rollback_and_reused_keys_serial() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let pin = format!("root:{public}");
    let windows = [(12, "z", NOW, ONLINE_END)];
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    common::mirror_keys(path, "previous-keys.json", 2, EXPIRES, &windows);
    let verify = || verify_mirror(path, &pin, NOW, &["--previous-keys", "previous-keys.json"]);

    common::mirror_keys(path, "keys.json", 1, EXPIRES, &windows);
    let output = verify();
    assert_eq!(output.status.code(), Some(1));
    rejected(
        &output,
        "registry keys serial 1 is older than previously seen serial 2",
    );
    common::mirror_keys(path, "keys.json", 2, "2026-06-29T00:00:00Z", &windows);
    let output = verify();
    assert_eq!(output.status.code(), Some(1));
    rejected(&output, "keys.json serial reused with different content");
    common::mirror_keys(path, "keys.json", 2, EXPIRES, &windows);
    success(&verify());
}

#[test]
fn verify_meta_rejects_reused_meta_serial_and_accepts_identical_signed_content() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let pin = format!("root:{public}");
    common::mirror_keys(path, "keys.json", 1, EXPIRES, &[(12, "z", NOW, ONLINE_END)]);
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    common::mirror_meta(path, "previous.json", 8, NOW, "2026-01-02T00:00:00Z");

    let verify = || verify_mirror(path, &pin, NOW, &["--previous", "previous.json"]);
    let output = verify();
    assert_eq!(output.status.code(), Some(1));
    rejected(&output, "meta.json serial reused with different content");

    let text = fs::read_to_string(path.join("meta.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    fs::write(
        path.join("previous.json"),
        serde_json::to_string_pretty(&value).unwrap(),
    )
    .unwrap();
    success(&verify());
}

#[test]
fn verify_meta_reports_expiry_of_the_key_that_signed_meta() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let pin = format!("root:{public}");
    let ending = (12, "z", NOW, "2026-01-02T00:00:00Z");
    let later = (13, "later", NOW, "2026-03-02T00:00:00Z");
    let boundary = (12, "z", NOW, "2026-01-31T00:00:00Z");
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-01-03T00:00:00Z");

    common::mirror_keys(path, "keys.json", 1, EXPIRES, &[ending, later]);
    let output = verify_mirror(path, &pin, NOW, &[]);
    assert_eq!(output.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("the online key that signed meta.json expires in less than 30 days")
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains(
        "The key list includes an online key that expires later, at 2026-03-02T00:00:00Z"
    ));

    let output = verify_mirror(path, &pin, NOW, &["--json"]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["online_key_expires_in_seconds"], 86_400);
    assert_eq!(report["later_online_key_expires_at"], later.3);

    let signed: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("meta.json")).unwrap()).unwrap();
    common::write_signed_meta_with_key(path, "meta.json", signed.clone(), "later", 13);
    let output = verify_mirror(path, &pin, NOW, &["--json"]);
    success(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["online_key_expires_in_seconds"], 5_184_000);
    assert!(report["later_online_key_expires_at"].is_null());

    common::write_signed_meta(path, "meta.json", signed);
    common::mirror_keys(path, "keys.json", 1, EXPIRES, &[boundary, later]);
    success(&verify_mirror(path, &pin, NOW, &[]));
    let output = verify_mirror(path, &pin, "2026-01-01T00:00:01Z", &["--json"]);
    assert_eq!(output.status.code(), Some(3));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["online_key_expires_in_seconds"], 2_591_999);
}

#[test]
fn verify_meta_checks_root_signature_and_key_list_expiry() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let (_, other) = fixture(path, "other", 99);
    let pin = format!("root:{public}");
    let wrong_pin = format!("root:{other}");
    let windows = [(12, "z", NOW, ONLINE_END)];
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-02-01T00:00:00Z");
    common::mirror_keys(path, "keys.json", 1, "2026-01-22T00:00:00Z", &windows);

    let output = verify_mirror(path, &wrong_pin, NOW, &[]);
    assert_eq!(output.status.code(), Some(1));
    rejected(&output, "invalid registry root signature");

    let bytes = fs::read(path.join("keys.json")).unwrap();
    let mut keys: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    keys["serial"] = 2.into();
    fs::write(path.join("keys.json"), keys.to_string()).unwrap();
    let output = verify_mirror(path, &pin, NOW, &[]);
    assert_eq!(output.status.code(), Some(1));
    rejected(&output, "invalid registry root signature");
    fs::write(path.join("keys.json"), bytes).unwrap();

    let output = verify_mirror(path, &pin, "2026-01-22T00:00:01Z", &[]);
    assert_eq!(output.status.code(), Some(1));
    rejected(&output, "registry keys expired");

    let exact = verify_mirror(path, &pin, NOW, &[]);
    success(&exact);
    let warning = verify_mirror(path, &pin, "2026-01-01T00:00:01Z", &[]);
    assert_eq!(warning.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&warning.stderr).contains("keys.json expires in less than 21 days")
    );
}

#[test]
fn verify_meta_reports_file_causes_and_rejects_invalid_signed_fields() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let pin = format!("root:{public}");
    common::mirror_keys(path, "keys.json", 1, EXPIRES, &[(12, "z", NOW, ONLINE_END)]);
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    let verify = |extra: &[&str]| verify_mirror(path, &pin, NOW, extra);
    let missing = verify(&["--previous", "missing.json"]);
    rejected(&missing, "missing.json");
    rejected(&missing, "No such file");

    let text = fs::read_to_string(path.join("meta.json")).unwrap();
    let mut meta: serde_json::Value = serde_json::from_str(&text).unwrap();
    meta["index_version"] = 2.into();
    fs::write(path.join("meta.json"), meta.to_string()).unwrap();
    let newer = verify(&[]);
    rejected(&newer, "meta.json");
    rejected(&newer, "newer than supported");

    meta["index_version"] = 1.into();
    meta["min_client"] = "invalid-version".into();
    common::write_signed_meta(path, "meta.json", meta);
    rejected(&verify(&[]), "min_client is not a semantic version");
    common::mirror_meta(path, "meta.json", 8, "2026-01-01T01:00:00Z", NOW);
    rejected(&verify(&[]), "expires before it was generated");
}

#[test]
fn verify_meta_identifies_local_baseline_errors() {
    let dir = scratch();
    let path = dir.path();
    let (_, public) = fixture(path, "root", 11);
    let pin = format!("root:{public}");
    common::mirror_keys(path, "keys.json", 1, EXPIRES, &[(12, "z", NOW, ONLINE_END)]);
    common::mirror_meta(path, "meta.json", 8, NOW, "2026-01-03T00:00:00Z");
    fs::create_dir(path.join("previous")).unwrap();
    for (flag, file) in [
        ("--previous", "meta.json"),
        ("--previous-keys", "keys.json"),
    ] {
        let baseline = format!("previous/{file}");
        fs::write(path.join(&baseline), "{").unwrap();
        let output = verify_mirror(path, &pin, NOW, &[flag, &baseline]);
        rejected(&output, &format!("previous \"{file}\": EOF"));
        let served = fs::read(path.join(file)).unwrap();
        fs::write(path.join(file), "{").unwrap();
        let output = verify_mirror(path, &pin, NOW, &[]);
        rejected(&output, &format!("error: \"{file}\": EOF"));
        fs::write(path.join(file), served).unwrap();
    }
}

#[test]
fn refuses_out_of_policy_expiry_without_writing_output() {
    let dir = scratch();
    let (seed, _) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    fixture(dir.path(), "second", 13);
    for (expires, online_end) in [
        ("2026-06-30T00:00:01Z", ONLINE_END),
        ("2026-04-30T23:59:59Z", ONLINE_END),
        (EXPIRES, "2026-05-01T00:00:01Z"),
    ] {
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
            let review = String::from_utf8_lossy(&result.stderr);
            for field in [
                action,
                "staging",
                NOW,
                "example",
                "body SHA-256: 70ef7a5ecb5411ff9028c235134bfd72d90d027ad9a3f601582edd2360316fbe",
            ] {
                assert!(review.contains(field), "{review}");
            }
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

fn sign_one(
    dir: &Path,
    serial: &str,
    public_file: &str,
    not_before: &str,
    serial_mode: &[&str],
) -> Output {
    sign_one_with(
        &mut command(dir),
        serial,
        public_file,
        not_before,
        serial_mode,
    )
}

fn sign_one_with(
    command: &mut Command,
    serial: &str,
    public_file: &str,
    not_before: &str,
    serial_mode: &[&str],
) -> Output {
    let entry = format!("online:{public_file}:{not_before}:{ONLINE_END}");
    let mut args = vec![
        "sign-keys",
        "--root-seed",
        "root.seed",
        "--root-id",
        "root",
        "--serial",
        serial,
        "--expires-at",
        EXPIRES,
        "--now",
        NOW,
        "--online",
        &entry,
        "--out",
        "keys.json",
    ];
    args.extend(serial_mode);
    command
        .env("KS_REGISTRY_TOOLS_TEST_CLOCK", "1")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn refuses_bare_or_mislabeled_seed_material_as_public_keys() {
    let dir = scratch();
    let (root_seed, _) = fixture(dir.path(), "root", 3);
    for byte in 3..=10 {
        let (seed, _) = fixture(dir.path(), "test", byte);
        fs::copy(dir.path().join("test.seed"), dir.path().join("x.bak")).unwrap();
        let result = sign_one(dir.path(), "1", "x.bak", NOW, &["--initial"]);
        rejected(
            &result,
            "this is either a seed or a public key file from an older version of the tool without the ed25519-public: marker; public keys must start with ed25519-public:",
        );
        no_seed(&result, &seed);
        assert!(!dir.path().join("keys.json").exists());
    }
    fs::copy(dir.path().join("test.pub"), dir.path().join("example.seed")).unwrap();
    rejected(
        &sign_one(dir.path(), "1", "example.seed", NOW, &["--initial"]),
        "looks like a seed",
    );
    fs::write(
        dir.path().join("root-mislabeled.pub"),
        format!("ed25519-public:{root_seed}"),
    )
    .unwrap();
    let result = sign_one(dir.path(), "1", "root-mislabeled.pub", NOW, &["--initial"]);
    rejected(&result, "looks like a seed");
    no_seed(&result, &root_seed);
}

#[test]
fn refuses_tagged_seed_copies_from_either_key_directory() {
    let dir = scratch();
    let other_dir = scratch();
    fixture(dir.path(), "root", 17);
    for (source, env_dir) in [
        (dir.path(), None),
        (other_dir.path(), Some(other_dir.path())),
    ] {
        let (seed, _) = fixture(source, "online", 3);
        // This fixture can pass public-key parsing until it is compared with the seed.
        assert!(knacksack_index::registry::decode_public_key(&seed).is_some());
        fs::write(
            dir.path().join("copied.pub"),
            format!("ed25519-public:{seed}"),
        )
        .unwrap();
        let mut command = command(dir.path());
        if let Some(env_dir) = env_dir {
            command.env("KS_REGISTRY_KEYS_DIR", env_dir);
        }
        let result = sign_one_with(&mut command, "1", "copied.pub", NOW, &["--initial"]);
        rejected(&result, "looks like a seed");
        no_seed(&result, &seed);
        assert!(!dir.path().join("keys.json").exists());
        fs::remove_file(source.join("online.seed")).unwrap();
    }
}

#[test]
fn enforces_the_online_start_boundary_and_hides_the_test_clock() {
    let dir = scratch();
    let (_, public) = fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    for subcommand in ["sign-keys", "verify-keys"] {
        let help = run(dir.path(), &[subcommand, "--help"]);
        success(&help);
        assert!(!String::from_utf8_lossy(&help.stdout).contains("--now"));
    }
    let rejected_start = sign_one(
        dir.path(),
        "1",
        "online.pub",
        "2026-01-01T00:05:01Z",
        &["--initial"],
    );
    rejected(&rejected_start, "5 minutes");
    success(&sign_one(
        dir.path(),
        "1",
        "online.pub",
        "2026-01-01T00:05:00Z",
        &["--initial"],
    ));
    let output = command(dir.path())
        .args([
            "verify-keys",
            "--file",
            "keys.json",
            "--root",
            &format!("root:{public}"),
            "--now",
            NOW,
        ])
        .output()
        .unwrap();
    rejected(&output, "KS_REGISTRY_TOOLS_TEST_CLOCK=1");
    let output = command(dir.path())
        .args([
            "sign-keys",
            "--initial",
            "--root-seed",
            "root.seed",
            "--root-id",
            "root",
            "--serial",
            "1",
            "--expires-at",
            EXPIRES,
            "--now",
            NOW,
            "--online",
            &format!("online:online.pub:{NOW}:{ONLINE_END}"),
            "--out",
            "new.json",
        ])
        .output()
        .unwrap();
    rejected(&output, "KS_REGISTRY_TOOLS_TEST_CLOCK=1");
}

#[test]
fn signs_only_initial_or_strictly_newer_verified_serials() {
    let dir = scratch();
    fixture(dir.path(), "root", 11);
    fixture(dir.path(), "online", 12);
    for serial in ["0", "2", "9007199254740992"] {
        let output = sign_one(dir.path(), serial, "online.pub", NOW, &["--initial"]);
        assert!(!output.status.success());
        assert!(!dir.path().join("keys.json").exists());
    }
    assert!(
        !sign_one(dir.path(), "1", "online.pub", NOW, &[])
            .status
            .success()
    );
    success(&sign_one(
        dir.path(),
        "1",
        "online.pub",
        NOW,
        &["--initial"],
    ));
    let prior = dir.path().join("prior.json");
    fs::rename(dir.path().join("keys.json"), &prior).unwrap();
    for serial in ["0", "1", "9007199254740992"] {
        assert!(
            !sign_one(
                dir.path(),
                serial,
                "online.pub",
                NOW,
                &["--current", "prior.json"]
            )
            .status
            .success()
        );
    }
    success(&sign_one(
        dir.path(),
        "9007199254740991",
        "online.pub",
        NOW,
        &["--current", "prior.json"],
    ));
    fs::remove_file(dir.path().join("keys.json")).unwrap();
    let (_, old_public) = fixture(dir.path(), "old", 11);
    fixture(dir.path(), "root", 19);
    rejected(
        &sign_one(
            dir.path(),
            "2",
            "online.pub",
            NOW,
            &["--current", "prior.json"],
        ),
        "invalid registry root signature",
    );
    let pin = format!("root:{old_public}");
    rejected(
        &sign_one(
            dir.path(),
            "2",
            "online.pub",
            NOW,
            &["--current", "prior.json", "--root", &pin],
        ),
        "conflicts",
    );
}

#[test]
fn advances_the_serial_during_rotation_with_an_explicit_old_root_pin() {
    let dir = scratch();
    let (_, old_public) = fixture(dir.path(), "root", 11);
    let (_, new_public) = fixture(dir.path(), "next", 12);
    fixture(dir.path(), "online", 13);
    success(&sign_one(
        dir.path(),
        "1",
        "online.pub",
        NOW,
        &["--initial"],
    ));
    let args = [
        "sign-keys",
        "--current",
        "keys.json",
        "--root-seed",
        "next.seed",
        "--root-id",
        "next",
        "--serial",
        "2",
        "--expires-at",
        EXPIRES,
        "--now",
        NOW,
        "--online",
        &format!("online:online.pub:{NOW}:{ONLINE_END}"),
        "--out",
        "rotated.json",
    ];
    rejected(&run(dir.path(), &args), "no pinned root key");
    let mut pinned = args.to_vec();
    let old_pin = format!("root:{old_public}");
    pinned.extend(["--root", &old_pin]);
    success(&run(dir.path(), &pinned));
    success(&run(
        dir.path(),
        &[
            "verify-keys",
            "--file",
            "rotated.json",
            "--now",
            NOW,
            "--root",
            &format!("next:{new_public}"),
        ],
    ));
}

fn operator_sign(dir: &Path, seed: &str, id: &str, action: &str, nonce: &str) -> Output {
    run(
        dir,
        &[
            "operator-sign",
            "--seed",
            seed,
            "--key-id",
            id,
            "--deployment-id",
            "staging",
            "--action",
            action,
            "--issued-at",
            NOW,
            "--nonce",
            nonce,
            "--body",
            "body.json",
            "--out",
            &format!("{id}.json"),
        ],
    )
}

#[test]
fn operator_sign_refuses_unsafe_seed_files_and_invalid_envelopes() {
    let dir = scratch();
    let (seed, _) = fixture(dir.path(), "one", 7);
    fs::write(dir.path().join("body.json"), "{}").unwrap();
    let path = dir.path().join("one.seed");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let output = operator_sign(dir.path(), "one.seed", "one", "transfer", "nonce");
    rejected(&output, "must be private");
    no_seed(&output, &seed);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&path, dir.path().join("alias.seed")).unwrap();
    rejected(
        &operator_sign(dir.path(), "alias.seed", "one", "transfer", "nonce"),
        "regular file",
    );
    rejected(
        &operator_sign(dir.path(), "one.seed", "one", "unknown", "nonce"),
        "unsupported operator action",
    );
    rejected(
        &operator_sign(dir.path(), "one.seed", "one", "transfer", "x/y"),
        "invalid operator nonce",
    );
    assert!(!dir.path().join("one.json").exists());
}

#[test]
fn operator_assembly_checks_encoding_signatures_and_distinct_keys() {
    let dir = scratch();
    fixture(dir.path(), "one", 7);
    fixture(dir.path(), "two", 8);
    fs::write(dir.path().join("body.json"), "{}").unwrap();
    success(&operator_sign(
        dir.path(),
        "one.seed",
        "one",
        "transfer",
        "nonce",
    ));
    success(&operator_sign(
        dir.path(),
        "one.seed",
        "alias",
        "transfer",
        "nonce",
    ));
    success(&operator_sign(
        dir.path(),
        "two.seed",
        "two",
        "transfer",
        "nonce",
    ));
    fs::write(
        dir.path().join("broken.json"),
        r#"{"key_id":"broken","value":"YWJj"}"#,
    )
    .unwrap();
    let assemble = |extra: &[&str]| {
        let mut args = vec![
            "operator-assemble",
            "--action",
            "transfer",
            "--issued-at",
            NOW,
            "--nonce",
            "nonce",
            "--body",
            "body.json",
            "--sig",
            "one.json",
            "--out",
            "request.json",
        ];
        args.extend(extra);
        run(dir.path(), &args)
    };
    rejected(
        &assemble(&["--sig", "one.json"]),
        "duplicate operator signature key id",
    );
    rejected(
        &assemble(&["--sig", "broken.json"]),
        "invalid operator signature encoding",
    );
    rejected(
        &assemble(&["--operator-key", "one:one.pub"]),
        "--deployment-id",
    );
    rejected(
        &assemble(&[
            "--deployment-id",
            "production",
            "--operator-key",
            "one:one.pub",
        ]),
        "invalid operator signature",
    );
    rejected(
        &assemble(&[
            "--deployment-id",
            "staging",
            "--operator-key",
            "one:two.pub",
        ]),
        "invalid operator signature",
    );
    rejected(
        &assemble(&[
            "--deployment-id",
            "staging",
            "--operator-key",
            "one:one.pub",
            "--sig",
            "alias.json",
            "--operator-key",
            "alias:one.pub",
        ]),
        "repeated operator public key",
    );
    success(&assemble(&[
        "--deployment-id",
        "staging",
        "--operator-key",
        "one:one.pub",
        "--sig",
        "two.json",
        "--operator-key",
        "two:two.pub",
    ]));
}

#[test]
fn keys_verification_requires_every_requested_root_in_the_overlay() {
    let dir = scratch();
    let (_, root_public) = fixture(dir.path(), "root", 11);
    let (_, second_public) = fixture(dir.path(), "second", 12);
    fixture(dir.path(), "online", 13);
    success(&sign_one(
        dir.path(),
        "1",
        "online.pub",
        NOW,
        &["--initial"],
    ));
    let root = format!("root:{root_public}");
    let second = format!("second:{second_public}");
    let args = [
        "verify-keys",
        "--root",
        &root,
        "--root",
        &second,
        "--file",
        "keys.json",
        "--now",
        NOW,
        "--root-overlay",
        "overlay.toml",
    ];
    let overlay = dir.path().join("overlay.toml");
    fs::write(&overlay, "deployment_id = 'staging'").unwrap();
    rejected(&run(dir.path(), &args), "configure root_keys");
    fs::write(&overlay, format!("[root_keys]\nroot = '{root_public}'")).unwrap();
    rejected(&run(dir.path(), &args), "second is not in root_keys");
    fs::write(
        &overlay,
        format!("[root_keys]\nroot = '{root_public}'\nsecond = '{second_public}'"),
    )
    .unwrap();
    success(&run(dir.path(), &args));
}
