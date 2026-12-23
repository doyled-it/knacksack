//! Transcript harness for the registry client quality gate (docs/proof).
//!
//! This is not a regression test and it is ignored by default. It serves a signed
//! sample registry over loopback HTTP (possible only in unit-test builds), then
//! runs the real command code in this process so the text is exactly what `ks`
//! prints. GitHub's device endpoints are replaced by a fake. Run it with:
//!
//! ```sh
//! KNACKSACK_CONFIG_DIR=<dir> KNACKSACK_STATE_DIR=<dir> KNACKSACK_CACHE_DIR=<dir> \
//! HOME=<dir> NO_COLOR=1 COLUMNS=80 \
//!   cargo test -p knacksack --lib --locked -- --ignored --nocapture \
//!   --test-threads=1 registry_client::proof_tests
//! ```

use std::{
    collections::{BTreeMap, VecDeque},
    env,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

use knacksack_index::powers::PowerTable;
use serde_json::{Value, json};

use super::{
    GetRequest, PostRequest, Response, Transport, TransportError,
    auth::GITHUB,
    client_tests::{public, signed_files},
};

type Replies = Arc<Mutex<VecDeque<(u16, String)>>>;

const ZEROS: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn identity(owner: &str, name: &str, ids: (u64, u64), created: &str) -> String {
    json!({"v":1,"type":"identity","owner":owner,"name":name,"owner_id":ids.0,"repo_id":ids.1,"created_at":created})
        .to_string()
}

/// One hook or MCP server whose declared powers hash to the recorded digest.
fn part(kind: &str, id: &str, powers: [&[&str]; 5]) -> Value {
    let owned = |list: &[&str]| list.iter().map(|v| v.to_string()).collect::<Vec<_>>();
    let declared = PowerTable::canonical(
        &owned(powers[0]),
        &owned(powers[1]),
        &owned(powers[2]),
        &owned(powers[3]),
        &owned(powers[4]),
    );
    json!({"kind":kind,"id":id,
        "digest":"sha256:1111111111111111111111111111111111111111111111111111111111111111",
        "powers":declared.digest(),"declared":declared})
}

fn publish(
    owner: &str,
    version: &str,
    description: &str,
    flagged: &[&str],
    executables: Vec<Value>,
) -> String {
    let published = if owner == "other" {
        "2026-12-09T01:00:00Z"
    } else {
        "2026-11-01T00:00:00Z"
    };
    json!({"v":1,"type":"publish","version":version,
        "source":format!("git+https://github.com/{owner}/repo"),
        "commit":COMMIT,"tag":format!("v{version}"),"checksum":ZEROS,
        "dependencies":[],"executables":executables,"agents":[],
        "description":description,"checks":{"manifest_valid":true,"flagged":flagged},
        "publisher":"oidc","published_at":published})
    .to_string()
}

fn yank(version: &str, kind: &str, reason: &str) -> String {
    json!({"v":1,"at":"2026-11-20T00:00:00Z","type":"yank","version":version,"kind":kind,"reason":reason})
        .to_string()
}

fn file(owner: &str, name: &str, lines: Vec<String>) -> (String, Vec<u8>) {
    (
        format!("v1/p/{owner}/{name}.jsonl"),
        (lines.join("\n") + "\n").into_bytes(),
    )
}

fn hint(short: &str, candidates: &[(&str, &str)]) -> (String, Vec<u8>) {
    let candidates: Vec<_> = candidates
        .iter()
        .map(|(owner, name)| json!({"owner":owner,"name":name}))
        .collect();
    (
        format!("v1/s/{short}.json"),
        json!({"v":1,"short":short,"candidates":candidates})
            .to_string()
            .into_bytes(),
    )
}

fn sample_registry() -> BTreeMap<String, Vec<u8>> {
    let sparse = vec![
        file(
            "team",
            "example",
            vec![
                identity("team", "example", (11, 22), "2026-10-01T00:00:00Z"),
                publish("team", "1.0.0", "Example skill pack", &[], vec![]),
                publish("team", "1.1.0", "Example skill pack", &[], vec![]),
                publish(
                    "team",
                    "1.2.0",
                    "Example skill pack",
                    &[],
                    vec![
                        part(
                            "hook",
                            "hooks/hooks.json:pre_tool_use:0:0",
                            [
                                &["~/.config/example"],
                                &[],
                                &["api.example.test"],
                                &[],
                                &["git"],
                            ],
                        ),
                        part(
                            "mcp",
                            "notes",
                            [
                                &["~/Documents/notes"],
                                &["~/Documents/notes"],
                                &[],
                                &["HOME"],
                                &[],
                            ],
                        ),
                    ],
                ),
                yank("1.1.0", "yank", "broken release"),
            ],
        ),
        file(
            "other",
            "example",
            vec![
                identity("other", "example", (31, 32), "2026-12-09T00:00:00Z"),
                publish("other", "1.0.0", "Another example", &[], vec![]),
            ],
        ),
        file(
            "team",
            "risky",
            vec![
                identity("team", "risky", (41, 42), "2026-09-01T00:00:00Z"),
                publish("team", "0.9.0", "Risky tools", &[], vec![]),
                publish(
                    "team",
                    "1.0.0",
                    "Risky tools",
                    &["hook runs a network command"],
                    vec![part(
                        "hook",
                        "hooks/hooks.json:pre_tool_use:0:0",
                        [&[], &[], &["api.risky.example"], &[], &["curl"]],
                    )],
                ),
                yank("1.0.0", "malware", "contains a credential stealer"),
            ],
        ),
        file(
            "team",
            "undeclared",
            vec![
                identity("team", "undeclared", (81, 82), "2026-09-01T00:00:00Z"),
                publish(
                    "team",
                    "1.0.0",
                    "Ships a server without declaring its powers",
                    &[
                        // What the service writes: a digest of the loaded parts, then the files.
                        &format!("undeclared content: sha256:{}", "5c".repeat(32)),
                        "undeclared mcp: notes",
                    ],
                    vec![],
                ),
            ],
        ),
        file(
            "team",
            "tampered",
            vec![
                identity("team", "tampered", (71, 72), "2026-09-01T00:00:00Z"),
                // The table was changed after the digest was computed.
                publish(
                    "team",
                    "1.0.0",
                    "Tampered table",
                    &[],
                    vec![part(
                        "hook",
                        "hooks/hooks.json:pre_tool_use:0:0",
                        [&[], &[], &["api.example.test"], &[], &["git"]],
                    )],
                )
                .replace("api.example.test", "other.example.test"),
            ],
        ),
        file(
            "team",
            "legacy",
            vec![
                identity("team", "legacy", (51, 52), "2026-08-01T00:00:00Z"),
                publish("team", "1.0.0", "Old tools", &[], vec![]),
                json!({"v":1,"at":"2026-11-25T00:00:00Z","type":"delist","reason":"archived"})
                    .to_string(),
            ],
        ),
        file(
            "other",
            "fresh",
            vec![
                identity("other", "fresh", (61, 62), "2026-12-09T00:00:00Z"),
                publish(
                    "other",
                    "1.0.0",
                    "A new package",
                    &["network: hooks/run.sh:3"],
                    vec![part(
                        "hook",
                        "hooks/hooks.json:session_start:0:0",
                        [
                            &["~"],
                            &["/tmp"],
                            &["*"],
                            &["HOME", "PATH"],
                            &["curl", "sh"],
                        ],
                    )],
                ),
            ],
        ),
        hint("example", &[("team", "example"), ("other", "example")]),
        hint("risky", &[("team", "risky")]),
        hint("legacy", &[("team", "legacy")]),
        hint("tampered", &[("team", "tampered")]),
        hint("fresh", &[("other", "fresh")]),
    ];
    signed_files(sparse)
}

fn serve(files: BTreeMap<String, Vec<u8>>, replies: Replies) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            if reader.read_line(&mut request).unwrap_or(0) == 0 {
                continue;
            }
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let mut parts = request.split_whitespace();
            let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let (status, bytes) = if method == "POST" {
                let (status, text) = replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or((500, "{}".into()));
                (status, text.into_bytes())
            } else {
                match files.get(path.trim_start_matches('/')) {
                    Some(bytes) => (200, bytes.clone()),
                    None => (404, Vec::new()),
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Reply\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = stream.write_all(&bytes);
        }
    });
    port
}

struct FakeGithub;

impl Transport for FakeGithub {
    fn get(&self, _: GetRequest<'_>) -> Result<Response, TransportError> {
        panic!("the device flow only posts")
    }

    fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError> {
        let body = if req.url.ends_with("/device/code") {
            json!({"device_code":"private-device-code","user_code":"ABCD-1234",
                "verification_uri":"https://github.com/login/device","expires_in":900,"interval":5})
        } else {
            json!({"access_token":"proof-access-token"})
        };
        Ok(Response::Body {
            status: 200,
            bytes: body.to_string().into_bytes(),
            etag: None,
        })
    }
}

fn ks(args: &[&str]) {
    println!("$ ks {}", args.join(" "));
    let argv = std::iter::once("ks")
        .chain(args.iter().copied())
        .map(OsString::from);
    let code = crate::run(argv) as u8;
    println!("[exit {code}]\n");
}

fn section(title: &str) {
    println!("## {title}\n");
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success());
}

fn project(root: &Path, name: &str, manifest: &str, lock: Option<&str>) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("pkg/skills/pkg")).unwrap();
    fs::write(dir.join("ks.toml"), manifest).unwrap();
    fs::write(
        dir.join("pkg/ks.toml"),
        "[package]\nname = 'pkg'\nversion = '0.1.0'\n",
    )
    .unwrap();
    fs::write(
        dir.join("pkg/skills/pkg/SKILL.md"),
        "---\nname: pkg\ndescription: local\n---\nbody\n",
    )
    .unwrap();
    if let Some(lock) = lock {
        fs::write(dir.join("ks.lock"), lock).unwrap();
    }
    dir
}

#[test]
fn search_hides_delisted_packages_in_text_and_json() {
    const CHILD: &str = "KNACKSACK_TEST_SEARCH_DELISTED_CHILD";
    if let Ok(args) = env::var(CHILD) {
        let argv = std::iter::once("ks")
            .chain(args.split_whitespace())
            .map(OsString::from);
        assert_eq!(crate::run(argv) as u8, 0);
        return;
    }

    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let config = root.join("config");
    let home = root.join("home");
    fs::create_dir(&config).unwrap();
    fs::create_dir(&home).unwrap();
    let port = serve(sample_registry(), Replies::default());
    fs::write(
        config.join("registry.toml"),
        format!(
            "url = 'http://127.0.0.1:{port}'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]\n",
            public(1)
        ),
    )
    .unwrap();
    let run = |args: &str| {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .env_clear()
            .env(CHILD, args)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("KNACKSACK_CONFIG_DIR", &config)
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .current_dir(root)
            .args([
                "--exact",
                "registry_client::proof_tests::search_hides_delisted_packages_in_text_and_json",
                "--nocapture",
            ]);
        #[cfg(windows)]
        if let Some(system_root) = env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stdout}\n{stderr}");
        (stdout, stderr)
    };

    let (text, _) = run("search le");
    assert!(text.contains("team/example "), "{text}");
    assert!(!text.contains("team/legacy"), "{text}");

    let search_json = |args| {
        let (stdout, stderr) = run(args);
        assert!(stderr.is_empty(), "{stderr}");
        let line = stdout.lines().find(|line| line.starts_with('[')).unwrap();
        serde_json::from_str::<Value>(line).unwrap()
    };
    let results = search_json("search le --json");
    let names: Vec<_> = results
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["package"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"team/example"), "{results}");
    assert!(!names.contains(&"team/legacy"), "{results}");

    let (text, stderr) = run("search legacy");
    assert!(!text.contains("team/legacy"), "{text}");
    assert_eq!(stderr, "No matching registry packages\n");
    assert_eq!(search_json("search legacy --json"), json!([]));

    let (info, _) = run("info team/legacy");
    assert!(
        info.lines().any(|line| line == "team/legacy [delisted]"),
        "{info}"
    );
}

#[test]
fn doctor_checks_the_signed_loopback_registry() {
    const CHILD: &str = "KNACKSACK_TEST_DOCTOR_REGISTRY_CHILD";
    if let Ok(expected) = env::var(CHILD) {
        let args = ["ks", "doctor", "-g", "--json"].map(OsString::from);
        assert_eq!((crate::run(args) as u8).to_string(), expected);
        return;
    }

    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    for dir in ["bin", "config", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    fs::write(root.join("config/ks.toml"), "[dependencies]\n").unwrap();
    let run = |expected: &str| {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .env_clear()
            .env(CHILD, expected)
            .env("HOME", root.join("home"))
            .env("USERPROFILE", root.join("home"))
            .env("PATH", root.join("bin"))
            .env("KNACKSACK_CONFIG_DIR", root.join("config"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state"))
            .current_dir(root)
            .args([
                "--exact",
                "registry_client::proof_tests::doctor_checks_the_signed_loopback_registry",
                "--nocapture",
            ]);
        #[cfg(windows)]
        if let Some(system_root) = env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_str::<Value>(stdout.lines().find(|line| line.starts_with('{')).unwrap())
            .unwrap()
    };

    let registry = root.join("config/registry.toml");
    fs::write(&registry, "invalid registry configuration").unwrap();
    assert_eq!(run("0"), json!({"status":"ok","findings":[]}));

    let mut files = sample_registry();
    files.insert(
        "v1/p/team/legacy.jsonl".into(),
        b"corrupt package response\n".to_vec(),
    );
    let port = serve(files, Replies::default());
    fs::write(
        &registry,
        format!(
            "url = 'http://127.0.0.1:{port}'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]\n",
            public(1)
        ),
    )
    .unwrap();
    let mut lock = String::from("version = 1\n");
    for (name, version) in [
        ("example", "1.1.0"),
        ("legacy", "1.0.0"),
        ("risky", "1.0.0"),
    ] {
        lock.push_str(&format!(
            "\n[[package]]\nname = '{name}'\nversion = '{version}'\nsource = 'git+https://github.com/team/repo'\nvia = 'registry:team/{name}'\ncommit = '{COMMIT}'\nchecksum = '{ZEROS}'\n"
        ));
    }
    fs::write(root.join("config/ks.lock"), lock).unwrap();
    let result = run("1");
    assert_eq!(result["status"], "problems");
    let findings = result["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["id"] == "yanked" && finding["severity"] == "warning")
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding["id"] == "malware" && finding["severity"] == "problem")
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding["headline"] == "not checked for yanks: legacy")
    );
    assert!(!root.join("state/registry").exists());
}

#[test]
fn info_and_outdated_use_signed_parts_even_with_a_locked_short_name() {
    const CHILD: &str = "KNACKSACK_TEST_INFO_OUTDATED";
    if let Ok(mode) = env::var(CHILD) {
        let args = match mode.as_str() {
            "info" => vec!["ks", "info", "demo"],
            _ => vec!["ks", "outdated", "--json"],
        };
        assert_eq!(crate::run(args.into_iter().map(OsString::from)) as u8, 0);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("config")).unwrap();
    fs::create_dir(root.join("home")).unwrap();
    let port = serve(
        signed_files(vec![
            file(
                "team",
                "demo",
                vec![
                    identity("team", "demo", (11, 22), "2026-10-01T00:00:00Z"),
                    publish("team", "1.0.0", "Old", &[], vec![]),
                    publish(
                        "team",
                        "1.1.0",
                        "New",
                        &["undeclared hooks: skills/demo/SKILL.md:pre_tool_use:0:0"],
                        vec![part("lsp", "pyright-lsp", [&[]; 5])],
                    ),
                ],
            ),
            hint("demo", &[("team", "demo")]),
        ]),
        Replies::default(),
    );
    fs::write(
        root.join("config/registry.toml"),
        format!(
            "url = 'http://127.0.0.1:{port}'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]\n",
            public(1)
        ),
    )
    .unwrap();
    fs::write(
        root.join("ks.toml"),
        "[dependencies]\ndemo = {registry='team/demo'}\n",
    )
    .unwrap();
    let lock = |agents: &str| {
        fs::write(root.join("ks.lock"), format!("version = 1\n[[package]]\nname = 'demo'\nversion = '1.0.0'\nsource = 'git+https://github.com/team/repo'\nvia = 'registry:team/demo'\ncommit = '{COMMIT}'\nchecksum = '{ZEROS}'\n{agents}")).unwrap();
    };
    let run = |mode| {
        let mut command = Command::new(env::current_exe().unwrap());
        command.env_clear().env(CHILD, mode)
            .env("HOME", root.join("home")).env("USERPROFILE", root.join("home"))
            .env("KNACKSACK_CONFIG_DIR", root.join("config"))
            .env("KNACKSACK_CACHE_DIR", root.join("cache"))
            .env("KNACKSACK_STATE_DIR", root.join("state")).current_dir(root)
            .args(["--exact", "registry_client::proof_tests::info_and_outdated_use_signed_parts_even_with_a_locked_short_name", "--nocapture"]);
        #[cfg(windows)]
        if let Some(system_root) = env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let result = command.output().unwrap();
        let stdout = String::from_utf8(result.stdout).unwrap();
        assert!(
            result.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        stdout
    };
    let notes = || {
        let stdout = run("outdated");
        let json: Value =
            serde_json::from_str(stdout.lines().find(|line| line.starts_with('{')).unwrap())
                .unwrap();
        json["notes"].clone()
    };
    lock("");
    assert_eq!(
        notes(),
        json!([
            "demo 1.1.0 adds or changes language server: pyright-lsp",
            "demo 1.1.0 contains undeclared hooks"
        ])
    );
    lock("agents = ['codex']\n");
    assert_eq!(notes(), json!([]));
    let output = run("info");
    assert!(
        output
            .lines()
            .any(|line| line == "Registry candidates for demo"),
        "{output}"
    );
    assert!(
        output
            .lines()
            .any(|line| line == "    language server: pyright-lsp (Claude Code)"),
        "{output}"
    );
}

#[test]
#[ignore = "prints the doctor registry transcript; see docs/proof/adopt-doctor.md"]
fn doctor_registry_transcript() {
    let config = PathBuf::from(env::var("KNACKSACK_CONFIG_DIR").expect("set KNACKSACK_CONFIG_DIR"));
    let port = serve(sample_registry(), Replies::default());
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("registry.toml"),
        format!(
            "url = 'http://127.0.0.1:{port}'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]\n",
            public(1)
        ),
    )
    .unwrap();
    fs::write(config.join("ks.toml"), "[dependencies]\n").unwrap();
    let mut lock = String::from("version = 1\n");
    for (name, version) in [("example", "1.1.0"), ("risky", "1.0.0")] {
        lock.push_str(&format!(
            "\n[[package]]\nname = '{name}'\nversion = '{version}'\nsource = 'git+https://github.com/team/repo'\nvia = 'registry:team/{name}'\ncommit = '{COMMIT}'\nchecksum = '{ZEROS}'\n"
        ));
    }
    fs::write(config.join("ks.lock"), lock).unwrap();
    section("Doctor: a yanked and a malware-flagged locked package");
    ks(&["doctor", "-g"]);
    section("Doctor offline");
    ks(&["doctor", "-g", "--offline"]);
}

#[test]
#[ignore = "prints the registry client transcript; see the module documentation"]
fn registry_client_transcript() {
    let config = PathBuf::from(env::var("KNACKSACK_CONFIG_DIR").expect("set KNACKSACK_CONFIG_DIR"));
    let scratch = tempfile::tempdir().unwrap();
    let replies = Replies::default();
    let port = serve(sample_registry(), replies.clone());
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("registry.toml"),
        format!(
            "url = 'http://127.0.0.1:{port}'\noauth_client_id = 'proof-client'\nroot_keys = [{{ key_id = 'root', public = '{}' }}]\n",
            public(1)
        ),
    )
    .unwrap();
    GITHUB.with(|slot| *slot.borrow_mut() = Some(Rc::new(FakeGithub)));
    let reply = |status: u16, body: Value| {
        replies
            .lock()
            .unwrap()
            .push_back((status, body.to_string()));
    };

    section("Search");
    ks(&["search", "example"]);
    ks(&["search", "risky"]);
    ks(&["search", "no-such-package"]);

    section("Info");
    ks(&["info", "team/example"]);
    ks(&["info", "team/risky"]);
    ks(&["info", "example"]);
    ks(&["info", "-v", "team/example"]);
    ks(&["info", "fresh"]);
    ks(&["info", "team/undeclared"]);
    ks(&["info", "-v", "team/undeclared"]);
    ks(&["info", "team/tampered"]);

    section("Yank and unyank");
    reply(200, json!({"status":"ok"}));
    ks(&[
        "yank",
        "team/example",
        "1.0.0",
        "--reason",
        "superseded by 1.2.0",
    ]);
    reply(200, json!({"status":"ok"}));
    ks(&["unyank", "team/example", "1.1.0"]);
    reply(
        403,
        json!({"status":"error","error":{"kind":"admin_required","message":"not an admin"}}),
    );
    ks(&["yank", "team/example", "1.0.0"]);
    ks(&["yank", "team/example", "9.9.9"]);

    section("Publish");
    let package = scratch.path().join("package");
    fs::create_dir_all(package.join("skills/example")).unwrap();
    fs::write(
        package.join("ks.toml"),
        "[package]\nname = 'example'\nversion = '1.3.0'\ndescription = 'Example skill pack'\n",
    )
    .unwrap();
    fs::write(
        package.join("skills/example/SKILL.md"),
        "---\nname: example\ndescription: example\n---\nbody\n",
    )
    .unwrap();
    git(&package, &["init", "-q", "."]);
    git(&package, &["config", "user.name", "Proof"]);
    git(&package, &["config", "user.email", "proof@example.test"]);
    git(&package, &["add", "-A"]);
    git(&package, &["commit", "-q", "-m", "release"]);
    git(&package, &["tag", "v1.3.0"]);
    git(
        &package,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/team/example.git",
        ],
    );
    env::set_current_dir(&package).unwrap();
    ks(&["publish", "--dry-run"]);
    reply(
        201,
        json!({"status":"published","key":"team/example","version":"1.3.0","flags":[]}),
    );
    ks(&["publish"]);
    reply(
        202,
        json!({"status":"held","id":"hold-1","release_at":"2026-12-15T12:00:00Z"}),
    );
    ks(&["publish"]);
    reply(
        403,
        json!({"status":"error","error":{"kind":"owner_too_new","message":"owner account is 2 days old"}}),
    );
    ks(&["publish"]);

    section("Short names and the lock");
    let ambiguous = project(
        scratch.path(),
        "ambiguous",
        "[dependencies]\nexample = '^1'\n",
        None,
    );
    env::set_current_dir(&ambiguous).unwrap();
    ks(&["lock"]);
    let cooling = project(
        scratch.path(),
        "cooling",
        "[dependencies]\nfresh = '^1'\n",
        None,
    );
    env::set_current_dir(&cooling).unwrap();
    ks(&["lock"]);
    let delisted = project(
        scratch.path(),
        "delisted",
        "[dependencies]\nlegacy = '^1'\n",
        None,
    );
    env::set_current_dir(&delisted).unwrap();
    ks(&["lock"]);
    let locked = format!(
        "version = 1\n[[package]]\nname = 'risky'\nversion = '1.0.0'\nsource = 'git+https://github.com/team/repo'\nvia = 'registry:team/risky'\ncommit = '{COMMIT}'\nchecksum = '{ZEROS}'\n"
    );
    let malware = project(
        scratch.path(),
        "malware",
        "[dependencies]\nrisky = { registry = 'team/risky' }\nlocal = { path = 'pkg' }\n",
        Some(&locked),
    );
    env::set_current_dir(&malware).unwrap();
    ks(&["lock"]);
}
