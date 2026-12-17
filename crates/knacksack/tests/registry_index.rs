use knacksack::lock::{Lock, LockedPackage};
use knacksack::manifest::Agent;
use knacksack::output::diagnostic::Diagnostic;
use knacksack::registry::{
    Disagreement, Fetched, KeysFile, Meta, Mismatch, PackageFile, PackageKey, RegistryError,
    ShortNameHint, Snapshot, Timestamp, YankKind, compare_with_lock, cooling_elapsed,
    effective_now, malware_blocks_locked, verify_record,
};
use semver::Version;

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/registry")
        .join(format!("{name}.jsonl"));
    std::fs::read_to_string(path).unwrap()
}

fn package() -> PackageFile {
    PackageFile::parse(&"team/alpha".parse().unwrap(), &fixture("good")).unwrap()
}

#[test]
fn registry_records_reject_folder_marketplace_sources() {
    let key = "team/alpha".parse().unwrap();
    let folder = "path+../skills/plugins/alpha";
    for (git, expected) in [
        (
            "git+https://github.com/team/repo?subdir=plugin",
            "publish source must be a github.com repository",
        ),
        (
            "git+https://github.com/other/repo",
            "must be a canonical Git source",
        ),
    ] {
        let error = PackageFile::parse(&key, &fixture("good").replace(git, folder)).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn folds_package_events_in_order() {
    let file = package();
    assert_eq!(file.key.to_string(), "team/alpha");
    assert_eq!(file.latest_ids(), (3, 4));
    assert_eq!(file.created_at.to_string(), "2024-02-29T00:00:00Z");
    assert!(file.is_delisted());
    assert_eq!(file.versions.len(), 2);
    assert_eq!(
        file.resolvable_versions()
            .map(|(version, _)| version.to_string())
            .collect::<Vec<_>>(),
        ["1.0.0"]
    );
    let normal = "1.0.0".parse().unwrap();
    let malware = "1.1.0".parse().unwrap();
    assert_eq!(file.version(&normal).unwrap().yank_reason, None);
    let bad = file.version(&malware).unwrap();
    assert_eq!(bad.yank, Some(YankKind::Malware));
    assert_eq!(bad.yank_reason.as_deref(), Some("malware found"));
    assert!(malware_blocks_locked(&file, &malware));
    assert!(!malware_blocks_locked(&file, &normal));
}

#[test]
fn rejects_invalid_event_logs() {
    let key = "team/alpha".parse().unwrap();
    let duplicate = PackageFile::parse(&key, &fixture("duplicate-key")).unwrap_err();
    assert!(
        duplicate
            .to_string()
            .contains("duplicate JSON key \"nested\"")
    );
    for (name, expected) in [
        (
            "duplicate-version",
            "line 3: version 1.0.0 was already published",
        ),
        (
            "unknown-version",
            "line 1: registry format 2 is newer than supported format 1",
        ),
        (
            "wrong-source-owner",
            "line 2: publish source owner \"other\" does not match registry owner \"team\"",
        ),
        ("uppercase-owner", "line 1: invalid registry owner \"Team\""),
        (
            "unknown-yank",
            "line 2: yank refers to unpublished version 1.0.0",
        ),
        (
            "unknown-unyank",
            "line 2: unyank refers to unpublished version 1.0.0",
        ),
        (
            "unyank-malware",
            "line 4: cannot unyank version 1.1.0 after a malware yank",
        ),
        ("identity-not-first", "line 1: first event must be identity"),
        (
            "duplicate-identity",
            "line 2: identity is only allowed as the first event",
        ),
        ("bom", "line 1: JSON must omit the byte order mark"),
        ("long-line", "line 1: package line exceeds 65536 bytes"),
        (
            "bad-time",
            "line 2: invalid UTC timestamp \"2024-02-30T01:00:00Z\"",
        ),
        (
            "other-host",
            "line 2: publish source must be a github.com repository",
        ),
        ("blank-line", "line 2: blank package line"),
        (
            "powers-digest-mismatch",
            "line 2: declared powers of hook \"setup\" do not match its powers digest",
        ),
        (
            "powers-unsorted",
            "line 2: powers net must be sorted by UTF-8 bytes without duplicates",
        ),
        ("powers-missing", "line 2: missing field `declared`"),
        (
            "powers-extra-key",
            "line 2: unknown field `cap`, expected one of `fs`, `net`, `env`, `exec`",
        ),
        (
            "powers-too-long",
            "line 2: powers exec has an entry longer than 128 bytes",
        ),
        (
            "early-publish",
            "line 2: published_at is earlier than identity created_at",
        ),
        (
            "unknown-event",
            "line 2: unknown registry event type \"future\"",
        ),
        ("missing-version", "line 1: missing field `v`"),
        ("missing-type", "line 1: missing field `type`"),
        (
            "wrong-identity",
            "line 1: identity key team/different does not match package key team/alpha",
        ),
        (
            "early-delist",
            "line 2: delist requires an earlier publish event",
        ),
    ] {
        let error = PackageFile::parse(&key, &fixture(name)).unwrap_err();
        assert_eq!(error.to_string(), expected, "{name}");
        if name == "unknown-version" {
            assert_eq!(Diagnostic::from(error).help, ["run `ks self update`"]);
        }
    }
}

#[test]
fn validates_keys_and_names() {
    let key: PackageKey = "42-team/sk.ill_2-a".parse().unwrap();
    assert_eq!(key.to_string(), "42-team/sk.ill_2-a");
    assert_eq!(key.name_skeleton(), "skill2a");
    for bad in [
        "team",
        "team/",
        "/skill",
        "team/a/b",
        "Team/skill",
        "team/Skill",
        "téam/skill",
        "team/%41",
        "team--one/skill",
        "-team/a",
        "team-/a",
        "team/_a",
        "1234567890123456789012345678901234567890/a",
    ] {
        assert!(bad.parse::<PackageKey>().is_err(), "{bad}");
    }
}

#[test]
fn checks_package_line_endings_and_size_in_bytes() {
    let text = fixture("good");
    let first = text.lines().next().unwrap();
    let key = "team/alpha".parse().unwrap();
    assert_eq!(
        PackageFile::parse(&key, text.strip_suffix('\n').unwrap()).unwrap(),
        PackageFile::parse(&key, &text).unwrap(),
    );
    assert_eq!(
        PackageFile::parse(&key, &format!("{first}\r\n"))
            .unwrap_err()
            .to_string(),
        "line 1: package lines must use LF line endings",
    );
    let exact = format!("{first}{}", " ".repeat(65_536 - first.len()));
    assert_eq!(exact.len(), 65_536);
    assert!(PackageFile::parse(&key, &exact).is_ok());
    let long = format!("{first}{}", "é".repeat(32_768));
    assert_eq!(
        PackageFile::parse(&key, &first.replace(",\"type\"", ",\r\"type\""))
            .unwrap_err()
            .to_string(),
        "line 1: package lines must use LF line endings",
    );
    assert_eq!(
        PackageFile::parse(&key, &long).unwrap_err().to_string(),
        "line 1: package line exceeds 65536 bytes",
    );
}

#[test]
fn rejects_wrong_length_publish_commits() {
    let text = fixture("good");
    let mut lines = text.lines();
    let identity = lines.next().unwrap();
    let valid: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let key = "team/alpha".parse().unwrap();
    for length in [4, 39, 41] {
        let mut record = valid.clone();
        record["commit"] = serde_json::json!("a".repeat(length));
        assert_eq!(
            PackageFile::parse(&key, &format!("{identity}\n{record}"))
                .unwrap_err()
                .to_string(),
            "line 2: publish commit must contain 40 lowercase hex digits",
            "commit length {length}",
        );
    }
}

#[test]
fn rejects_malformed_publish_fields() {
    let text = fixture("good");
    let mut lines = text.lines();
    let identity = lines.next().unwrap();
    let valid: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let key = "team/alpha".parse().unwrap();
    for (path, invalid, expected) in [
        (
            "/version",
            serde_json::json!("1.0"),
            "unexpected end of input while parsing minor version number",
        ),
        (
            "/source",
            serde_json::json!("git+https://github.com/TEAM/repo"),
            "expected a canonical Git or path source identifier",
        ),
        (
            "/source",
            serde_json::json!("git+https://github.com:444/team/repo"),
            "publish source must be a github.com repository",
        ),
        (
            "/commit",
            serde_json::json!("ABCD".repeat(10)),
            "publish commit must contain 40 lowercase hex digits",
        ),
        (
            "/checksum",
            serde_json::json!("sha256:short"),
            "expected sha256: followed by 64 lowercase hex digits",
        ),
        (
            "/dependencies/0/name",
            serde_json::json!("BETA"),
            "invalid dependency name \"BETA\"",
        ),
        (
            "/dependencies/0/req",
            serde_json::json!("later"),
            "unexpected character 'l' while parsing major version number",
        ),
        (
            "/dependencies/0/source",
            serde_json::json!("git+https://GitHub.com/team/repo"),
            "expected a canonical Git or path source identifier",
        ),
        (
            "/executables/0/kind",
            serde_json::json!("daemon"),
            "unknown variant `daemon`, expected one of `hook`, `mcp`, `lsp`, `monitor`, `module`, `setting`",
        ),
        (
            "/executables/0/id",
            serde_json::json!(""),
            "executable id must be nonempty",
        ),
        (
            "/executables/0/digest",
            serde_json::json!("blake3:bad"),
            "expected sha256: followed by 64 lowercase hex digits",
        ),
        (
            "/executables/0/powers",
            serde_json::json!("sha256:short"),
            "expected sha256: followed by 64 lowercase hex digits",
        ),
        (
            "/agents",
            serde_json::json!(["unknown"]),
            "unknown variant `unknown`, expected `claude` or `codex`",
        ),
        (
            "/description",
            serde_json::json!("two\nlines"),
            "publish description must be one line",
        ),
        (
            "/checks/manifest_valid",
            serde_json::json!("true"),
            "invalid type: string \"true\", expected a boolean",
        ),
        (
            "/checks/flagged",
            serde_json::json!([42]),
            "invalid type: integer `42`, expected a string",
        ),
        (
            "/publisher",
            serde_json::json!("password"),
            "unknown variant `password`, expected `oidc` or `device`",
        ),
    ] {
        let mut record = valid.clone();
        *record.pointer_mut(path).unwrap() = invalid;
        assert_eq!(
            PackageFile::parse(&key, &format!("{identity}\n{record}"))
                .unwrap_err()
                .to_string(),
            format!("line 2: {expected}"),
            "{path}",
        );
    }

    let mut record = valid;
    record["dependencies"][0]
        .as_object_mut()
        .unwrap()
        .remove("source");
    assert_eq!(
        PackageFile::parse(&key, &format!("{identity}\n{record}"))
            .unwrap_err()
            .to_string(),
        "line 2: missing field `source`",
    );
}

#[test]
fn rejects_build_metadata_path_dependencies_and_duplicate_agents() {
    let text = fixture("good");
    let mut lines = text.lines();
    let identity = lines.next().unwrap();
    let record = lines.next().unwrap();
    let agent = Agent::Claude.as_str();
    for (before, after, expected) in [
        (
            "\"1.0.0\"",
            "\"1.0.0+a\"".to_owned(),
            "line 2: publish version 1.0.0+a must omit build metadata",
        ),
        (
            "git+https://github.com/other/repo",
            "path+relative".to_owned(),
            "line 2: dependency \"beta\" source must be a canonical Git source",
        ),
        (
            "\"agents\":[]",
            format!("\"agents\":[\"{agent}\",\"{agent}\"]"),
            "line 2: publish agents must not contain duplicates",
        ),
    ] {
        let publish = record.replacen(before, &after, 1);
        let result = PackageFile::parse(
            &"team/alpha".parse().unwrap(),
            &format!("{identity}\n{publish}"),
        );
        assert_eq!(result.unwrap_err().to_string(), expected);
    }
}

#[test]
fn parses_canonical_utc_times_and_applies_cooling() {
    for (text, seconds) in [
        ("0000-01-01T00:00:00Z", -62167219200),
        ("1969-12-31T23:59:59Z", -1),
        ("1970-01-01T00:00:00Z", 0),
        ("2000-02-29T12:34:56Z", 951827696),
        ("9999-12-31T23:59:59Z", 253402300799),
    ] {
        let value: Timestamp = text.parse().unwrap();
        assert_eq!(value.unix_seconds(), seconds);
        assert_eq!(value.to_string(), text);
    }
    for bad in [
        "1900-02-29T00:00:00Z",
        "2024-04-31T00:00:00Z",
        "2024-01-00T00:00:00Z",
        "2024-01-01T24:00:00Z",
        "2024-01-01T01:60:00Z",
        "2024-01-01T01:00:60Z",
        "2024-01-01T00:00:00+00:00",
        "2024-01-01T00:00:00.1Z",
        "2024-1-01t00:00:00z",
        "2024-00-01T00:00:00Z",
        "2024-01-01Té:00:00Z",
    ] {
        assert!(bad.parse::<Timestamp>().is_err(), "{bad}");
    }
    let created = "2024-02-25T00:00:00Z".parse().unwrap();
    let local = "2024-03-02T23:59:59Z".parse().unwrap();
    let generated = "2024-03-03T00:00:00Z".parse().unwrap();
    assert!(!cooling_elapsed(created, local, 7));
    assert!(cooling_elapsed(created, effective_now(local, generated), 7));
    assert!(!cooling_elapsed(generated, local, 0));
}

const META: &str = r#"{"index_version":1,"serial":42,"generated_at":"2024-03-01T00:00:00Z",
"expires_at":"2024-03-04T00:00:00Z","cooling_days":7,"min_client":"0.1.0",
"snapshot_digest":"sha256:c79dd268afd59677721b804740c38caa9fc311c5aeefa9711d13a3a08ddb7a33",
"signature":{"key_id":"test","value":"YQ=="}}"#;

#[test]
fn checks_meta_freshness_and_formats_signature_input() {
    let meta = Meta::parse(META).unwrap();
    assert_eq!(meta.signature.key_id, "test");
    assert_eq!(meta.signature.value, "YQ==");
    assert_eq!(
        meta.signed_message(),
        concat!(
            "knacksack-index-v1\n",
            "serial=42\n",
            "generated_at=2024-03-01T00:00:00Z\n",
            "expires_at=2024-03-04T00:00:00Z\n",
            "cooling_days=7\n",
            "min_client=0.1.0\n",
            "snapshot_digest=sha256:c79dd268afd59677721b804740c38caa9fc311c5aeefa9711d13a3a08ddb7a33\n",
        )
    );
    let now = "2024-02-29T00:00:00Z".parse().unwrap();
    assert!(meta.check_fresh(now, Some(42)).is_ok());
    assert_eq!(
        meta.check_fresh(now, Some(43)).unwrap_err().to_string(),
        "registry serial 42 is older than previously seen serial 43"
    );
    assert_eq!(
        meta.check_fresh("2024-02-28T23:59:59Z".parse().unwrap(), None)
            .unwrap_err()
            .to_string(),
        "registry snapshot was generated more than one day ahead of the local clock"
    );
    assert_eq!(
        meta.check_fresh("2024-03-04T00:00:01Z".parse().unwrap(), None)
            .unwrap_err()
            .to_string(),
        "registry snapshot expired at 2024-03-04T00:00:00Z"
    );
}

#[test]
fn rejects_newer_meta_before_reading_version_specific_fields() {
    let error = Meta::parse(r#"{"index_version":2,"foo":1}"#).unwrap_err();
    assert!(matches!(error, RegistryError::NewerVersion(2)));
    assert_eq!(Diagnostic::from(error).help, ["run `ks self update`"]);
    assert_eq!(
        Meta::parse(&META.replace("\"cooling_days\":7", "\"cooling_days\":8"))
            .unwrap()
            .cooling_days,
        8,
    );
}

#[test]
fn rejects_zero_registry_versions() {
    let text = fixture("good");
    let key = "team/alpha".parse().unwrap();
    let event = text.replacen("\"v\":1", "\"v\":0", 1);
    assert_eq!(
        PackageFile::parse(&key, &event).unwrap_err().to_string(),
        "line 1: unsupported registry format 0",
    );
    let hint = r#"{"v":0,"short":"alpha","candidates":[{"owner":"team","name":"alpha"}]}"#;
    assert_eq!(
        ShortNameHint::parse(hint).unwrap_err().to_string(),
        "unsupported registry format 0",
    );
    let meta = META.replace("\"index_version\":1", "\"index_version\":0");
    assert_eq!(
        Meta::parse(&meta).unwrap_err().to_string(),
        "unsupported registry format 0",
    );
}

#[test]
fn builds_canonical_snapshot_and_checks_sparse_reads() {
    // Python reference (s is the UTF-8 JSON string in the fixture):
    // from hashlib import sha256
    // sha256(s.encode("utf-8")).hexdigest()
    let files = [
        ("v1/s/b.json".into(), b"{}".to_vec()),
        ("v1/p/é".into(), vec![]),
        ("v1/p/a".into(), b"one".to_vec()),
    ];
    let (json, digest) = Snapshot::build(&files).unwrap();
    assert_eq!(
        json,
        include_str!("fixtures/registry/snapshot.json").trim_end()
    );
    assert_eq!(
        digest.to_string(),
        "sha256:c053e116fcea7a4f248f3846691de9cf1e11b5067c9db412a23ae74b1a63867f",
    );
    let snapshot = Snapshot::parse(&json).unwrap();
    assert!(snapshot.check_file("v1/p/a", b"one").is_ok());
    for bytes in [b"two".as_slice(), b"longer"] {
        assert!(matches!(
            snapshot.check_file("v1/p/a", bytes),
            Err(RegistryError::SnapshotMismatch { .. })
        ));
    }
    assert!(matches!(
        snapshot.check_file("v1/s/missing.json", b""),
        Err(RegistryError::SnapshotUnlisted { .. })
    ));
}

#[test]
fn rejects_invalid_snapshot_metadata() {
    let json = include_str!("fixtures/registry/snapshot.json");
    for (from, to) in [
        ("\"v\":1", "\"v\":2"),
        ("\"v\":1", "\"v\":0"),
        ("\"v\":1", "\"v\":1,\"v\":1"),
        ("\"len\":3", "\"len\":3,\"len\":3"),
        ("\"len\":3", "\"len\":-1"),
        ("7692c3ad", "7692C3AD"),
        ("7692c3ad", "7692c3"),
    ] {
        assert!(
            Snapshot::parse(&json.replacen(from, to, 1)).is_err(),
            "{to}"
        );
    }
    for path in [
        "v1/meta.json",
        "v1/prefix/a",
        "v1/s/",
        "v1/p/../meta.json",
        "v1/p//a",
        "v1/p/x\\\\y",
    ] {
        assert!(
            Snapshot::parse(&json.replace("v1/p/a", path)).is_err(),
            "{path}"
        );
        assert!(Snapshot::build(&[(path.into(), vec![])]).is_err(), "{path}");
    }
    assert!(Snapshot::build(&[("v1/s/a".into(), vec![]), ("v1/s/a".into(), vec![1])]).is_err());
    assert!(Snapshot::parse(&json.replace("v1/p/é", "v1/p/a")).is_err());
}

#[test]
fn signs_keys_in_order_and_checks_inclusive_validity() {
    let keys = KeysFile::parse(include_str!("fixtures/registry/keys.json")).unwrap();
    assert_eq!(keys.signature.key_id, "root1");
    assert_eq!(keys.signature.value, "YQ==");
    assert_eq!(
        keys.signed_message(),
        concat!(
            "knacksack-keys-v1\n",
            "serial=7\n",
            "expires_at=2027-01-01T00:00:00Z\n",
            "key=a,Yg==,2026-12-01T00:00:00Z,2026-12-31T00:00:00Z\n",
            "key=z,Yw==,2026-12-10T00:00:00Z,2027-03-01T00:00:00Z\n",
        )
    );
    for time in ["2026-12-01T00:00:00Z", "2026-12-31T00:00:00Z"] {
        assert!(keys.key_valid_at("a", time.parse().unwrap()));
        assert!(!keys.key_valid_at("missing", time.parse().unwrap()));
    }
    for time in ["2026-11-30T23:59:59Z", "2026-12-31T00:00:01Z"] {
        assert!(!keys.key_valid_at("a", time.parse().unwrap()));
    }
}

#[test]
fn rejects_invalid_key_lists() {
    let json = include_str!("fixtures/registry/keys.json");
    for (from, to) in [
        ("\"v\":1", "\"v\":2"),
        ("\"key_id\":\"z\"", "\"key_id\":\"a\""),
        ("\"key_id\":\"z\"", "\"key_id\":\"z\",\"key_id\":\"z\""),
        ("\"key_id\":\"z\"", "\"key_id\":\"z,other\""),
        ("Yw==", "Yw==\\n"),
        ("2027-03-01", "2026-12-09"),
    ] {
        assert!(
            KeysFile::parse(&json.replacen(from, to, 1)).is_err(),
            "{to}"
        );
    }
}

#[test]
fn hints_validate_keys_but_leave_candidate_selection_to_the_client() {
    let json = r#"{"v":1,"short":"alpha","candidates":[{"owner":"team","name":"different"}]}"#;
    let hint = ShortNameHint::parse(json).unwrap();
    assert_eq!(hint.short, "alpha");
    assert_eq!(hint.candidates[0].to_string(), "team/different");
    assert!(ShortNameHint::parse(&json.replace("team", "Team")).is_err());
    assert!(ShortNameHint::parse(&json.replace("alpha", "Alpha")).is_err());
    assert!(ShortNameHint::parse(&json.replace("\"v\":1", "\"v\":2")).is_err());
}

#[test]
fn rejects_duplicate_hint_candidates() {
    let json = r#"{"v":1,"short":"alpha","candidates":[{"owner":"team","name":"alpha"},{"owner":"other","name":"alpha"},{"owner":"team","name":"alpha"}]}"#;
    assert_eq!(
        ShortNameHint::parse(json).unwrap_err().to_string(),
        "duplicate hint candidate team/alpha",
    );
}

#[test]
fn verifies_fetched_package_and_compares_lock_fields() {
    let file = package();
    let record = &file.version(&Version::new(1, 0, 0)).unwrap().record;
    let exec = &record.executables[0];
    let mut fetched = Fetched {
        commit: record.commit.clone(),
        tree_checksum: record.checksum.clone(),
        manifest_name: file.key.name.clone(),
        executables: vec![(
            exec.kind,
            exec.id.clone(),
            exec.digest.clone(),
            exec.powers.clone(),
        )],
    };
    assert_eq!(verify_record(&file.key, record, &fetched), Ok(()));
    let mut unexpected = fetched.executables[0].clone();
    unexpected.1 = "unexpected".into();
    let mut extra = fetched.clone();
    extra
        .executables
        .extend([fetched.executables[0].clone(), unexpected]);
    assert_eq!(
        verify_record(&file.key, record, &extra).unwrap_err(),
        [
            Mismatch::DuplicateExecutable(exec.kind, exec.id.clone()),
            Mismatch::UnexpectedExecutable(exec.kind, "unexpected".into()),
        ],
    );
    let mut altered = record.clone();
    altered.source = "git+https://github.com/other/repo".parse().unwrap();
    fetched.commit.clear();
    fetched.tree_checksum = exec.digest.clone();
    fetched.manifest_name = "wrong".into();
    let (_, _, digest, powers) = &mut fetched.executables[0];
    std::mem::swap(digest, powers);
    assert_eq!(
        verify_record(&file.key, &altered, &fetched).unwrap_err(),
        [
            Mismatch::Commit,
            Mismatch::Checksum,
            Mismatch::Name,
            Mismatch::SourceOwner,
            Mismatch::ExecutableDigest(exec.kind, exec.id.clone()),
            Mismatch::ExecutablePowers(exec.kind, exec.id.clone()),
        ]
    );
    fetched.executables.clear();
    assert!(
        verify_record(&file.key, record, &fetched)
            .unwrap_err()
            .contains(&Mismatch::MissingExecutable(exec.kind, exec.id.clone()))
    );

    let mut locked: LockedPackage = Lock::parse(&format!(
        "version = 1\n[[package]]\nname = \"alpha\"\nsource = \"{}\"\ncommit = \"{}\"\nchecksum = \"{}\"\n",
        record.source, record.commit, record.checksum,
    )).unwrap().packages.remove(0);
    assert!(compare_with_lock(record, &locked).is_empty());
    assert!(
        knacksack_index::registry::compare_with_lock(
            record,
            knacksack_index::registry::LockedFields {
                source: &locked.source,
                commit: locked.commit.as_deref(),
                checksum: &locked.checksum,
            },
        )
        .is_empty()
    );
    locked.source = altered.source;
    locked.commit = None;
    locked.checksum = exec.digest.clone();
    assert_eq!(
        compare_with_lock(record, &locked),
        [
            Disagreement::Source,
            Disagreement::Commit,
            Disagreement::Checksum
        ]
    );
}
