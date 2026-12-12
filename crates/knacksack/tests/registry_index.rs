use knacksack::lock::{Lock, LockedPackage};
use knacksack::output::diagnostic::Diagnostic;
use knacksack::registry::{
    Disagreement, Fetched, Meta, Mismatch, PackageFile, PackageKey, ShortNameHint, Timestamp,
    YankKind, compare_with_lock, cooling_elapsed, effective_now, malware_blocks_locked,
    root_digest, verify_record,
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
    for (name, expected) in [
        (
            "duplicate-key",
            "line 1: duplicate JSON key \"nested\" at line 1 column 145",
        ),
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
        PackageFile::parse(&key, &long).unwrap_err().to_string(),
        "line 1: package line exceeds 65536 bytes",
    );
}

#[test]
fn rejects_malformed_publish_fields() {
    let text = fixture("good");
    let mut lines = text.lines();
    let identity = lines.next().unwrap();
    let valid: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let key = "team/alpha".parse().unwrap();
    for (path, invalid) in [
        ("/version", serde_json::json!("1.0")),
        (
            "/source",
            serde_json::json!("git+https://github.com/TEAM/repo"),
        ),
        (
            "/source",
            serde_json::json!("git+https://github.com:444/team/repo"),
        ),
        ("/commit", serde_json::json!("ABCD".repeat(10))),
        ("/checksum", serde_json::json!("sha256:short")),
        ("/dependencies/0/name", serde_json::json!("BETA")),
        ("/dependencies/0/req", serde_json::json!("later")),
        (
            "/dependencies/0/source",
            serde_json::json!("git+https://GitHub.com/team/repo"),
        ),
        ("/executables/0/kind", serde_json::json!("daemon")),
        ("/executables/0/id", serde_json::json!("")),
        ("/executables/0/digest", serde_json::json!("blake3:bad")),
        ("/executables/0/powers", serde_json::json!("sha256:short")),
        ("/agents", serde_json::json!(["unknown"])),
        ("/description", serde_json::json!("two\nlines")),
        ("/checks/manifest_valid", serde_json::json!("true")),
        ("/checks/flagged", serde_json::json!([42])),
        ("/publisher", serde_json::json!("password")),
    ] {
        let mut record = valid.clone();
        *record.pointer_mut(path).unwrap() = invalid;
        assert!(
            PackageFile::parse(&key, &format!("{identity}\n{record}")).is_err(),
            "{path}"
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
"root_digest":"sha256:c79dd268afd59677721b804740c38caa9fc311c5aeefa9711d13a3a08ddb7a33",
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
            "root_digest=sha256:c79dd268afd59677721b804740c38caa9fc311c5aeefa9711d13a3a08ddb7a33\n",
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
    let future = Meta::parse(&META.replace("\"index_version\":1", "\"index_version\":2")).unwrap();
    assert_eq!(
        future.check_fresh(now, None).unwrap_err().to_string(),
        "registry format 2 is newer than supported format 1"
    );
}

#[test]
fn hashes_index_paths_and_file_bytes_in_order() {
    // Python reference:
    // from hashlib import sha256 as h
    // files = [(b"v1/s/b.json", b"{}"), (b"v1/p/a/b.jsonl", b"{}\n")]
    // h(b"knacksack-index-root-v1\0" + b"".join(
    //     p + b"\0" + h(v).hexdigest().encode() + b"\n" for p, v in sorted(files)
    // )).hexdigest()
    let files = [
        ("v1/s/b.json".to_owned(), b"{}".to_vec()),
        ("v1/p/a/b.jsonl".to_owned(), b"{}\n".to_vec()),
    ];
    assert_eq!(root_digest(&files), Meta::parse(META).unwrap().root_digest);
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
