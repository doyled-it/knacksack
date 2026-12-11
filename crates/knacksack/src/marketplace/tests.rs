use serde_json::json;

use super::*;
use crate::git::testutil::Fixture;

fn read(files: &[(&str, &[u8], bool)]) -> Result<Marketplace, MarketplaceError> {
    let fixture = Fixture::new();
    let commit = fixture.commit_files(files);
    fixture.publish();
    let (repo, fetch) = fixture.cache();
    repo.ensure_commit(&fetch, &commit).unwrap();
    let identity = SourceId::parse_git("git@github.com:example/market.git", None).unwrap();
    let marketplace = Marketplace::read(&repo, &commit, &identity, &fetch)?;

    for entry in &marketplace.plugins {
        if let PluginEntry::Supported(plugin) = entry
            && plugin
                .source
                .as_str()
                .starts_with("git+https://github.com/example/market")
        {
            assert_eq!(plugin.pin, Pin::Rev(commit.clone()));
            assert!(matches!(&plugin.fetch, FetchUrl::Local(path) if path == fixture.remote()));
        }
    }
    Ok(marketplace)
}

fn plugin(entry: &PluginEntry) -> &MarketplacePlugin {
    let PluginEntry::Supported(plugin) = entry else {
        panic!("expected a supported plugin");
    };
    plugin
}

fn diagnostic(result: Result<Marketplace, MarketplaceError>) -> Diagnostic {
    match result {
        Ok(_) => panic!("expected an invalid marketplace"),
        Err(error) => error.into(),
    }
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
    let catalog = read(&[
        (".claude-plugin/marketplace.json", manifest, false),
        (".agents/plugins/marketplace.json", b"invalid", false),
    ])
    .unwrap();
    assert_eq!(catalog.name, "toolbox");
    assert_eq!(catalog.plugin_root.as_deref(), Some("extensions"));
    assert_eq!(catalog.renames["old-local"].as_deref(), Some("local"));
    assert_eq!(catalog.renames["removed"], None);
    let local = plugin(&catalog.plugins[0]);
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
                marketplace: "tools".into()
            }
        ]
    );
    let remote = plugin(&catalog.plugins[1]);
    assert_eq!(remote.source.as_str(), "git+https://github.com/owner/repo");
    assert_eq!(remote.pin, Pin::None);
    let workspace = plugin(&catalog.plugins[2]);
    assert_eq!(
        workspace.source.as_str(),
        "git+https://example.org/tools?subdir=packages/format"
    );
    assert_eq!(
        workspace.pin,
        Pin::Rev("abcdef0123456789abcdef0123456789abcdef01".parse().unwrap())
    );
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

    for (entry, name, cause) in [
        (&market.plugins[0], "bad-sha", "40 hexadecimal"),
        (&market.plugins[1], "http", "HTTP"),
        (&market.plugins[2], "file", "Git URL"),
        (&market.plugins[3], "helper", "Git URL"),
        (&market.plugins[4], "parent", "relative path"),
    ] {
        let PluginEntry::Invalid {
            name: invalid,
            reason,
        } = entry
        else {
            panic!("expected an invalid plugin");
        };
        assert_eq!(invalid, name);
        assert!(reason.headline.contains(name));
        assert!(reason.causes.join(" ").contains(cause));
        assert!(!reason.help.is_empty());
    }
    let PluginEntry::Unsupported { name, kind, reason } = &market.plugins[5] else {
        panic!("expected an unsupported plugin");
    };
    assert_eq!((name.as_str(), kind.as_str()), ("script", "command"));
    assert!(reason.headline.contains(name) && reason.headline.contains(kind));
    assert!(!reason.help.is_empty());
    assert_eq!(plugin(&market.plugins[6]).name, "ok");
}

#[test]
fn rejects_wrong_shaped_plugins_without_falling_back() {
    for (manifest, key) in [
        (&br#"{"name":"tools","plugins":{}}"#[..], "plugins"),
        (&br#"{"name":"tools","plugins":[[]]}"#[..], "plugins[0]"),
    ] {
        let error = diagnostic(read(&[
            (".claude-plugin/marketplace.json", manifest, false),
            (
                ".agents/plugins/marketplace.json",
                br#"{"name":"fallback","plugins":[]}"#,
                false,
            ),
        ]));
        assert!(error.causes.join(" ").contains(key));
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

    let manifest = json!({"name":"é".repeat(2049),"plugins":[]}).to_string();
    let error = diagnostic(read(&[(
        ".claude-plugin/marketplace.json",
        manifest.as_bytes(),
        false,
    )]));
    assert!(error.causes.join(" ").contains("4096"));
}
