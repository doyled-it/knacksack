use serde_json::json;

use super::*;
use crate::git::testutil::Fixture;

fn read(files: &[(&str, &[u8], bool)]) -> Result<Marketplace, MarketplaceError> {
    let fixture = Fixture::new();
    read_fixture(&fixture, files).map(|(market, _)| market)
}

fn read_fixture(
    fixture: &Fixture,
    files: &[(&str, &[u8], bool)],
) -> Result<(Marketplace, Commit), MarketplaceError> {
    let commit = fixture.commit_files(files);
    fixture.publish();
    let (repo, fetch) = fixture.cache();
    repo.ensure_commit(&fetch, &commit).unwrap();
    let identity = SourceId::parse_git("git@github.com:example/market.git", None).unwrap();
    let marketplace = Marketplace::read(&repo, &commit, &identity, &fetch)?;

    Ok((marketplace, commit))
}

fn plugin(entry: &PluginEntry) -> &MarketplacePlugin {
    let PluginEntry::Supported(plugin) = entry else {
        panic!("expected a supported plugin");
    };
    plugin
}

fn diagnostic(result: Result<Marketplace, MarketplaceError>) -> Diagnostic {
    let diagnostic = match result {
        Ok(_) => panic!("expected an invalid marketplace"),
        Err(error) => Diagnostic::from(error),
    };
    assert_diagnostic(&diagnostic);
    diagnostic
}

fn assert_diagnostic(diagnostic: &Diagnostic) {
    assert!(!diagnostic.headline.trim().is_empty());
    assert!(
        diagnostic.causes.iter().any(|line| !line.trim().is_empty()),
        "missing cause for {}",
        diagnostic.headline
    );
    assert!(
        diagnostic.help.iter().any(|line| !line.trim().is_empty()),
        "missing help for {}",
        diagnostic.headline
    );
}

#[test]
fn resolves_git_sources_and_preserves_marketplace_data() {
    let manifest = br#"{
      "name": "toolbox",
      "metadata": {"pluginRoot": "./extensions/", "description": "Developer tools"},
      "renames": {"old-local": "local", "removed": null},
      "plugins": [
        {"name": "local", "version": "1.2.0", "source": "./plugins//local",
         "dependencies": ["shared", {"name": "lint", "marketplace": "tools"}]},
        {"name": "remote", "source": {"source": "url", "url": "git@github.com:Owner/Repo.git"}},
        {"name": "workspace", "source": {"source": "git-subdir", "url": "https://example.org/tools",
          "path": "./packages/format", "sha": "ABCDEF0123456789ABCDEF0123456789ABCDEF01", "ref": "main"}},
        {"name": "alias", "source": {"source": "github", "repo": "Owner/Repo", "ref": "v1"}},
        {"name": "branch", "source": {"source": "github", "repo": "Owner/Repo", "ref": "refs/heads/edge"}},
        {"name": "tag", "source": {"source": "github", "repo": "Owner/Repo", "ref": "refs/tags/v2"}}
      ]
    }"#;
    let fixture = Fixture::new();
    let (catalog, commit) = read_fixture(
        &fixture,
        &[
            (".claude-plugin/marketplace.json", manifest, false),
            (".agents/plugins/marketplace.json", b"invalid", false),
        ],
    )
    .unwrap();
    assert_eq!(catalog.name, "toolbox");
    assert_eq!(catalog.plugin_root.as_deref(), Some("extensions"));
    assert_eq!(catalog.renames["old-local"].as_deref(), Some("local"));
    assert_eq!(catalog.renames["removed"], None);
    let local = plugin(&catalog.plugins[0]);
    assert_eq!(local.name, "local");
    assert_eq!(local.pin, Pin::Rev(commit));
    assert!(matches!(&local.fetch, FetchUrl::Local(path) if path == fixture.remote()));
    assert_eq!(local.version.as_deref(), Some("1.2.0"));
    assert_eq!(
        local.source.as_str(),
        "git+https://github.com/example/market?subdir=extensions/plugins/local"
    );
    assert_eq!(
        local.declared_dependencies,
        [
            DeclaredDep::Bare("shared".into()),
            DeclaredDep::Qualified {
                name: "lint".into(),
                marketplace: Some("tools".into()),
                version: None,
            }
        ]
    );
    let remote = plugin(&catalog.plugins[1]);
    assert_eq!(remote.source.as_str(), "git+https://github.com/owner/repo");
    assert_eq!(remote.repo, remote.source);
    assert_eq!(remote.subdir, None);
    assert_eq!(remote.pin, Pin::None);
    let workspace = plugin(&catalog.plugins[2]);
    assert_eq!(
        workspace.source.as_str(),
        "git+https://example.org/tools?subdir=packages/format"
    );
    assert_eq!(workspace.repo.as_str(), "git+https://example.org/tools");
    assert_eq!(workspace.subdir.as_deref(), Some("packages/format"));
    assert_eq!(
        workspace.pin,
        Pin::Rev("abcdef0123456789abcdef0123456789abcdef01".parse().unwrap())
    );
    assert_eq!(workspace.ref_hint.as_deref(), Some("main"));
    assert_eq!(plugin(&catalog.plugins[3]).ref_hint, None);
    assert_eq!(plugin(&catalog.plugins[3]).pin, Pin::Ref("v1".into()));
    assert_eq!(plugin(&catalog.plugins[4]).pin, Pin::Branch("edge".into()));
    assert_eq!(plugin(&catalog.plugins[5]).pin, Pin::Tag("v2".into()));
    let groups = catalog.by_identity();
    assert_eq!(
        groups[&remote.source]
            .iter()
            .map(|plugin| plugin.name.as_str())
            .collect::<Vec<_>>(),
        ["remote", "alias", "branch", "tag"]
    );
}

#[test]
fn falls_back_to_a_codex_marketplace_with_a_local_source() {
    let market = read(&[(
        ".agents/plugins/marketplace.json",
        br#"{"name":"tools","plugins":[{"name":"check","source":{"source":"local","path":"./check"}}]}"#,
        false,
    )])
    .unwrap();
    let check = plugin(&market.plugins[0]);
    assert_eq!(
        check.source.as_str(),
        "git+https://github.com/example/market?subdir=check"
    );
    assert_eq!(check.version, None);
    assert!(check.declared_dependencies.is_empty());
}

#[test]
fn absent_marketplace_files_suggest_checking_the_repository() {
    let error = diagnostic(read(&[]));
    assert!(error.headline.contains("marketplace"));
    assert!(
        error
            .help
            .iter()
            .any(|line| line.contains("check the repository is a marketplace"))
    );
}

#[test]
fn duplicate_names_identify_both_entries() {
    let error = diagnostic(read(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"tools","plugins":[{"name":"check","source":"./one"},{"name":"check","source":"./two"}]}"#,
        false,
    )]));
    assert!(error.headline.contains("check"));
    let causes = error.causes.join(" ");
    assert!(causes.contains("plugins[0]") && causes.contains("plugins[1]"));
    assert!(!error.help.is_empty());
}

#[test]
fn unsupported_and_invalid_sources_keep_their_diagnostics_and_other_plugins() {
    let market = read(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"tools","plugins":[
          {"name":"bad-sha","source":{"source":"github","repo":"owner/repo","sha":"xyz"}},
          {"name":"http","source":{"source":"url","url":"http://example.org/owner/repo"}},
          {"name":"file","source":{"source":"url","url":"file:///tmp/repo"}},
          {"name":"helper","source":{"source":"url","url":"ext::git-upload-pack"}},
          {"name":"parent","source":"./plugins/../other"},
          {"name":"script","source":{"source":"command","command":"/bin/example"}},
          {"name":"ok","source":"./ok"}
        ]}"#,
        false,
    )])
    .unwrap();

    for (index, (entry, name, cause)) in [
        (&market.plugins[0], "bad-sha", "40 hexadecimal"),
        (&market.plugins[1], "http", "HTTP"),
        (&market.plugins[2], "file", "Git URL"),
        (&market.plugins[3], "helper", "Git URL"),
        (&market.plugins[4], "parent", "relative path"),
    ]
    .into_iter()
    .enumerate()
    {
        let PluginEntry::Invalid {
            index: invalid_index,
            name: invalid,
            diagnostic: reason,
        } = entry
        else {
            panic!("expected an invalid plugin");
        };
        assert_eq!(*invalid_index, index);
        assert_eq!(invalid.as_deref(), Some(name));
        assert!(reason.headline.contains(name));
        assert!(reason.causes.join(" ").contains(cause));
        assert!(!reason.help.is_empty());
    }
    let PluginEntry::Unsupported { name, kind, reason } = &market.plugins[5] else {
        panic!("expected an unsupported plugin");
    };
    assert_eq!((name.as_str(), kind.as_str()), ("script", "command"));
    assert!(reason.headline.contains(name) && reason.headline.contains(kind));
    assert_diagnostic(reason);
    assert_eq!(plugin(&market.plugins[6]).name, "ok");
}

#[test]
fn rejects_unparsable_marketplaces_and_non_array_plugins_without_falling_back() {
    for (manifest, cause) in [
        (&br#"{"name":"tools","plugins":{}}"#[..], "plugins"),
        (&br#"{"name":"tools","plugins":"wrong"}"#[..], "plugins"),
        (&br#"{"name":"tools","plugins":["#[..], "line 1"),
    ] {
        let error = diagnostic(read(&[
            (".claude-plugin/marketplace.json", manifest, false),
            (
                ".agents/plugins/marketplace.json",
                br#"{"name":"fallback","plugins":[]}"#,
                false,
            ),
        ]));
        assert!(error.causes.join(" ").contains(cause));
        assert!(!error.help.is_empty());
    }
}

#[test]
fn rejects_unsafe_plugin_root_and_absolute_paths_even_with_a_prefix() {
    let error = diagnostic(read(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"tools","metadata":{"pluginRoot":"../private"},"plugins":[]}"#,
        false,
    )]));
    assert!(error.causes.join(" ").contains("metadata.pluginRoot"));

    let market = read(&[(
        ".claude-plugin/marketplace.json",
        br#"{"name":"tools","metadata":{"pluginRoot":"plugins"},"plugins":[
          {"name":"absolute","source":"/elsewhere"},{"name":"drive","source":"./C:/elsewhere"}
        ]}"#,
        false,
    )])
    .unwrap();
    assert!(
        market
            .plugins
            .iter()
            .all(|entry| matches!(entry, PluginEntry::Invalid { .. }))
    );
}

#[test]
fn rejects_an_oversize_blob_before_parsing() {
    let file = vec![b'x'; 4 * 1024 * 1024 + 1];
    let error = diagnostic(read(&[(".claude-plugin/marketplace.json", &file, false)]));
    assert!(error.causes.join(" ").contains("4 MiB"));
    assert!(!error.help.is_empty());
}

#[test]
fn enforces_plugin_count_and_string_byte_limits() {
    let plugins = vec![json!({"name":"repeat","source":"./repeat"}); 5001];
    let manifest = json!({"name":"tools","plugins":plugins}).to_string();
    let error = diagnostic(read(&[(
        ".claude-plugin/marketplace.json",
        manifest.as_bytes(),
        false,
    )]));
    assert!(error.causes.join(" ").contains("5000"));

    let market = parse_plugins(vec![
        json!({"name":"check","version":"é".repeat(2049),"source":"./check"}),
    ]);
    assert!(
        invalid_entry(&market.plugins[0], 0, Some("check"))
            .causes
            .join(" ")
            .contains("4096")
    );
}

fn invalid_entry<'a>(entry: &'a PluginEntry, index: usize, name: Option<&str>) -> &'a Diagnostic {
    let PluginEntry::Invalid {
        index: found,
        name: actual,
        diagnostic,
    } = entry
    else {
        panic!("expected plugins[{index}] to be invalid");
    };
    assert_eq!(*found, index);
    assert_eq!(actual.as_deref(), name);
    assert_diagnostic(diagnostic);
    diagnostic
}

fn parse_manifest(manifest: &str) -> Result<Marketplace, MarketplaceError> {
    let identity = SourceId::parse_git("https://github.com/example/market", None).unwrap();
    let fetch = FetchUrl::parse("https://github.com/example/market").unwrap();
    let commit = "abcdef0123456789abcdef0123456789abcdef01".parse().unwrap();
    Marketplace::parse(
        MANIFESTS[0],
        manifest.as_bytes(),
        &identity,
        &fetch,
        &commit,
    )
}

fn parse_plugins(plugins: Vec<Value>) -> Marketplace {
    parse_manifest(&json!({"name":"Tools", "plugins":plugins}).to_string()).unwrap()
}

#[test]
fn url_marketplace_supports_only_public_https_git_sources() {
    let marketplace = Marketplace::parse_bytes(
        br#"{"name":"Tools","plugins":[
          {"name":"relative","source":"./plugins/relative"},
          {"name":"local","source":{"source":"local","path":"plugins/local"}},
          {"name":"ssh","source":{"source":"url","url":"git@github.com:example/tool"}},
          {"name":"https","source":{"source":"github","repo":"example/tool"}}
        ]}"#,
        MarketplaceSource::Url {
            key: "https://example.org/catalog.json",
        },
    )
    .unwrap();
    assert!(matches!(
        &marketplace.plugins[0],
        PluginEntry::Unsupported { kind, reason, .. }
            if kind == "relative-path"
                && reason.causes == ["a marketplace read from a URL has no repository for relative paths"]
    ));
    assert!(
        matches!(&marketplace.plugins[1], PluginEntry::Unsupported { kind, .. } if kind == "relative-path")
    );
    assert!(
        matches!(&marketplace.plugins[2], PluginEntry::Unsupported { kind, .. } if kind == "non-https-git")
    );
    assert!(matches!(&marketplace.plugins[3], PluginEntry::Supported(plugin) if !plugin.is_local));
}

#[test]
fn marketplace_diagnostics_include_headline_cause_and_help() {
    for manifest in [
        "[]",
        "{",
        r#"{"name":"Tools","plugins":[{"name":"tool"},{"name":"Tool"}]}"#,
    ] {
        diagnostic(parse_manifest(manifest));
    }
    diagnostic(read(&[("README", b"no manifest", false)]));

    let fixture = Fixture::new();
    let (repo, fetch) = fixture.cache();
    let identity = SourceId::parse_git("https://example.org/market", None).unwrap();
    let unavailable = "abcdef0123456789abcdef0123456789abcdef01".parse().unwrap();
    diagnostic(Marketplace::read(&repo, &unavailable, &identity, &fetch));

    let marketplace = parse_plugins(vec![
        json!(null),
        json!({"name":"invalid","source":"../other"}),
        json!({"name":"unsupported","source":{"source":"command"}}),
    ]);
    for entry in &marketplace.plugins {
        match entry {
            PluginEntry::Invalid { diagnostic, .. } => assert_diagnostic(diagnostic),
            PluginEntry::Unsupported { reason, .. } => assert_diagnostic(reason),
            PluginEntry::Supported(_) | PluginEntry::Folder(_) => {
                panic!("expected a rejected plugin")
            }
        }
    }
}

#[test]
fn malformed_entries_leave_well_formed_neighbors_available() {
    let market = parse_plugins(vec![
        json!({"name":"NullDeps","source":".","dependencies":null}),
        json!({"name":"BadVersion","source":".","version":1}),
        json!({"source":"."}),
        json!({"name":"BadSource","source":true}),
        json!({"name":"MissingSource"}),
        json!([]),
        json!({"name":"InvalidDep","source":".","dependencies":[["nested"]]}),
        json!({"name":"NumericDepVersion","source":".","dependencies":[{"name":"nested","version":2}]}),
        json!({"name":"Good","source":"./good"}),
    ]);
    for (index, name) in [
        Some("NullDeps"),
        Some("BadVersion"),
        None,
        Some("BadSource"),
        Some("MissingSource"),
        None,
        Some("InvalidDep"),
        Some("NumericDepVersion"),
    ]
    .into_iter()
    .enumerate()
    {
        invalid_entry(&market.plugins[index], index, name);
    }
    assert_eq!(market.name, "Tools");
    assert_eq!(plugin(&market.plugins[8]).name, "Good");
}

#[test]
fn allows_name_only_dependencies_and_preserves_declared_versions() {
    let market = parse_plugins(vec![json!({
        "name":"Consumer", "source":"./consumer",
        "dependencies":["bare", {"name":"only"}, {"name":"versioned","version":"^1.2"},
                        {"name":"qualified","marketplace":"Other","version":"*"}]
    })]);
    assert_eq!(
        plugin(&market.plugins[0]).declared_dependencies,
        [
            DeclaredDep::Bare("bare".into()),
            DeclaredDep::Qualified {
                name: "only".into(),
                marketplace: None,
                version: None
            },
            DeclaredDep::Qualified {
                name: "versioned".into(),
                marketplace: None,
                version: Some("^1.2".into())
            },
            DeclaredDep::Qualified {
                name: "qualified".into(),
                marketplace: Some("Other".into()),
                version: Some("*".into())
            },
        ]
    );
}

#[test]
fn resolves_dot_sources_and_a_dot_plugin_root() {
    for manifest in [
        r#"{"name":"Tools","plugins":[{"name":"Dot","source":"."},{"name":"Slash","source":"./"}]}"#,
        r#"{"name":"Tools","metadata":{"pluginRoot":"./"},"plugins":[
            {"name":"Dot","source":"."},{"name":"Slash","source":{"source":"local","path":"./"}}]}"#,
        r#"{"name":"Tools","metadata":{"pluginRoot":"extensions"},"plugins":[
            {"name":"Dot","source":"."},{"name":"Slash","source":"./"}]}"#,
    ] {
        let market = parse_manifest(manifest).unwrap();
        for entry in &market.plugins {
            assert_eq!(
                plugin(entry).source.as_str(),
                "git+https://github.com/example/market"
            );
        }
    }
}

#[test]
fn validates_marketplace_and_plugin_names() {
    for name in [
        "",
        ".",
        "..",
        "-tool",
        "one/two",
        "one\\two",
        "bad\x1b[31m",
        &"é".repeat(65),
    ] {
        let manifest = json!({"name":name,"plugins":[]}).to_string();
        assert!(
            parse_manifest(&manifest).is_err(),
            "accepted marketplace name {name:?}"
        );
        let market = parse_plugins(vec![json!({"name":name,"source":"./ok"})]);
        let diagnostic = invalid_entry(&market.plugins[0], 0, Some(name));
        assert!(!diagnostic.headline.contains('\x1b'));
    }
    let max = "é".repeat(64);
    let manifest = json!({"name":max,"plugins":[{"name":max,"source":"./ok"}]}).to_string();
    let market = parse_manifest(&manifest).unwrap();
    assert_eq!(market.name, max);
    assert_eq!(plugin(&market.plugins[0]).name, max);
}

#[test]
fn duplicate_names_fold_unicode_case() {
    let error = parse_manifest(r#"{"name":"Tools","plugins":[{"name":"ÉCHO","source":"./one"},{"name":"écho","source":"./two"}]}"#).unwrap_err();
    let rendered = error.to_string();
    assert!(
        rendered.contains("ÉCHO") && rendered.contains("écho"),
        "{rendered}"
    );
}

#[test]
fn rejects_git_syntax_and_pins_on_local_sources() {
    let market = parse_plugins(vec![
        json!({"name":"Scheme","source":"other/https://example.test/repo"}),
        json!({"name":"Colon","source":"./host:owner/repo"}),
        json!({"name":"LocalSha","source":{"source":"local","path":"./ok","sha":"abcdef0123456789abcdef0123456789abcdef01"}}),
        json!({"name":"LocalRef","source":{"source":"local","path":"./ok","ref":"main"}}),
        json!({"name":"StringRef","source":"./ok","ref":"main"}),
        json!({"name":"StringSha","source":"./ok","sha":"abcdef0123456789abcdef0123456789abcdef01"}),
    ]);
    for (index, name) in [
        "Scheme",
        "Colon",
        "LocalSha",
        "LocalRef",
        "StringRef",
        "StringSha",
    ]
    .into_iter()
    .enumerate()
    {
        let diagnostic = invalid_entry(&market.plugins[index], index, Some(name));
        if index >= 2 {
            assert!(
                diagnostic
                    .causes
                    .join(" ")
                    .contains("only apply to Git sources")
            );
        }
    }
}

#[test]
fn rejects_non_root_marketplace_identities_before_reading_git() {
    let fixture = Fixture::new();
    let (repo, fetch) = fixture.cache();
    let unavailable = "abcdef0123456789abcdef0123456789abcdef01".parse().unwrap();
    for identity in [
        SourceId::path("market").unwrap(),
        SourceId::parse_git("https://example.org/market", Some("tools")).unwrap(),
    ] {
        let error = diagnostic(Marketplace::read(&repo, &unavailable, &identity, &fetch));
        assert!(
            error.headline.contains("marketplace identity"),
            "{}",
            error.headline
        );
    }
}

#[test]
fn rejects_invalid_unqualified_refs_branches_and_tags() {
    let garbage = [
        "",
        "-",
        "-option",
        "x\n",
        "x\x1b",
        "one..two",
        "refs/heads/",
        "refs/tags/",
        "refs/heads/-option",
        "refs/tags/one..two",
        "a b",
        "a@{b",
        "a.lock",
        "a//b",
        "a^{}",
    ];
    let rows = garbage.into_iter().enumerate().map(|(index, reference)| {
        json!({"name":format!("plugin-{index}"),"source":{"source":"github","repo":"Owner/Repo","ref":reference}})
    }).chain([json!({"name":"invalid-hint","source":{"source":"github","repo":"Owner/Repo",
        "sha":"abcdef0123456789abcdef0123456789abcdef01","ref":"refs/heads/"}})]).collect();
    let market = parse_plugins(rows);
    for (entry, reference) in market.plugins.iter().zip(garbage) {
        assert!(
            matches!(entry, PluginEntry::Invalid { .. }),
            "accepted {reference:?}"
        );
    }
    invalid_entry(
        &market.plugins[garbage.len()],
        garbage.len(),
        Some("invalid-hint"),
    );
}

#[test]
fn validates_github_shorthand_without_printing_credentials() {
    let forbidden = [
        "-owner/repo",
        ".owner/repo",
        "owner/.repo",
        "owner/-repo",
        "one/",
        "/two",
        "one/two/three",
        "one/twó",
        "one/two?secret-query",
        "user:secret-pass@host/repo",
        "https://user:secret-pass@host/repo?secret-query",
    ];
    let rows = forbidden.into_iter().enumerate().map(|(index, repo)| {
        json!({"name":format!("plugin-{index}"),"source":{"source":"github","repo":repo}})
    }).collect();
    let market = parse_plugins(rows);
    for (entry, repo) in market.plugins.iter().zip(forbidden) {
        let PluginEntry::Invalid {
            diagnostic: reason, ..
        } = entry
        else {
            panic!("accepted {repo:?}");
        };
        let rendered = format!("{:?} {:?}", reason.headline, reason.causes);
        assert!(!rendered.contains("secret-pass") && !rendered.contains("secret-query"));
    }
    let market = parse_plugins(vec![
        json!({"name":"valid","source":{"source":"github","repo":"A_b-2/C.d_e-3"}}),
    ]);
    assert_eq!(
        plugin(&market.plugins[0]).source.as_str(),
        "git+https://github.com/a_b-2/c.d_e-3"
    );
}

#[test]
fn plugin_debug_and_source_errors_keep_credentials_out() {
    let market = parse_plugins(vec![
        json!({"name":"valid","source":{"source":"url","url":"https://user:secret-pass@example.org/private"}}),
        json!({"name":"bad","source":{"source":"url","url":"https://user:secret-pass@example.org/private?token=secret-query","ref":"-invalid"}}),
    ]);
    let debug = format!("{:?}", plugin(&market.plugins[0]));
    assert!(debug.contains("https://example.org/private"));
    let diagnostic = invalid_entry(&market.plugins[1], 1, Some("bad"));
    let rendered = format!(
        "{debug} {:?} {:?} {:?}",
        diagnostic.headline, diagnostic.causes, diagnostic.help
    );
    assert!(
        !rendered.contains("user:")
            && !rendered.contains("secret-pass")
            && !rendered.contains("secret-query")
    );
}

#[test]
fn supports_utf8_bom_and_null_renames() {
    let manifest = "\u{feff}{\"name\":\"Tools\",\"renames\":null,\"plugins\":[]}";
    let catalog = read(&[(MANIFESTS[0], manifest.as_bytes(), false)]).unwrap();
    assert!(catalog.renames.is_empty());
}

#[test]
fn duplicate_rename_keys_are_fatal() {
    let error =
        parse_manifest(r#"{"name":"Tools","renames":{"old":null,"old":"new"},"plugins":[]}"#)
            .unwrap_err();
    assert!(error.to_string().contains("duplicate rename"), "{error}");
}

#[test]
fn blob_read_allows_double_dots_inside_a_segment_and_rejects_parent_segments() {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(&[("files/a..b", b"ok", true)]);
    fixture.publish();
    let (repo, fetch) = fixture.cache();
    repo.ensure_commit(&fetch, &commit).unwrap();
    assert_eq!(
        repo.read_blob(&commit, "files/a..b", 2).unwrap().as_deref(),
        Some(&b"ok"[..])
    );
    assert!(repo.read_blob(&commit, "files/../a..b", 2).is_err());
}

#[test]
fn an_unusable_preferred_manifest_never_falls_back() {
    for symlink in [true, false] {
        let fixture = Fixture::new();
        fixture.commit_files(&[
            (MANIFESTS[1], br#"{"name":"Fallback","plugins":[]}"#, false),
            ("target", br#"{"name":"Wrong","plugins":[]}"#, false),
        ]);
        let commit = if symlink {
            fixture.add_symlink(MANIFESTS[0], b"../target");
            fixture.commit_index()
        } else {
            fixture.commit_files(&[(".claude-plugin/marketplace.json/child", b"text", false)])
        };
        fixture.publish();
        let (repo, fetch) = fixture.cache();
        repo.ensure_commit(&fetch, &commit).unwrap();
        let identity = SourceId::parse_git("https://example.org/market", None).unwrap();
        let error = diagnostic(Marketplace::read(&repo, &commit, &identity, &fetch));
        assert!(
            error.headline.contains("is not a regular file"),
            "{}",
            error.headline
        );
        let err: Diagnostic = repo
            .read_blob(&commit, MANIFESTS[0], MAX_BYTES)
            .unwrap_err()
            .into();
        assert!(
            err.headline.contains("is not a regular file"),
            "{}",
            err.headline
        );
    }
}

#[test]
fn accepts_exact_manifest_size_limit() {
    let mut file = br#"{"name":"Tools","plugins":[]}"#.to_vec();
    file.resize(4 * 1024 * 1024, b' ');
    assert_eq!(read(&[(MANIFESTS[0], &file, false)]).unwrap().name, "Tools");
    file.push(b' ');
    assert!(
        diagnostic(read(&[(MANIFESTS[0], &file, false)]))
            .causes
            .join(" ")
            .contains("4 MiB")
    );
}

#[test]
fn accepts_exact_plugin_count_limit() {
    let mut plugins = (0..5000)
        .map(|i| json!({"name":format!("tool-{i}"),"source":"./tools"}))
        .collect::<Vec<_>>();
    let manifest = |plugins: &[Value]| json!({"name":"Tools","plugins":plugins}).to_string();
    assert_eq!(
        parse_manifest(&manifest(&plugins)).unwrap().plugins.len(),
        5000
    );
    plugins.push(json!({"name":"extra","source":"./extra"}));
    assert!(
        parse_manifest(&manifest(&plugins))
            .unwrap_err()
            .to_string()
            .contains("5000")
    );
}

#[test]
fn reads_a_trimmed_airtable_entry_with_extra_catalog_metadata() {
    let market = parse_manifest(r#"{"name":"Tools","plugins":[{
        "name":"airtable",
        "source":{"source":"git-subdir","url":"https://github.com/Airtable/skills.git","path":"plugins/airtable",
                  "ref":"main","sha":"812ee67f1fd3d76fb45ff8df40afaa0448602ba8"},
        "author":{"name":"Airtable"}, "category":"productivity", "homepage":"https://www.airtable.com",
        "tags":["productivity"], "strict":false, "mcpServers":"./.mcp.json", "lspServers":{}
    }]}"#).unwrap();
    assert_eq!(
        plugin(&market.plugins[0]).source.as_str(),
        "git+https://github.com/airtable/skills?subdir=plugins/airtable"
    );
}
