use super::{DependencySpec, ManifestDoc, MarketplaceLocation, parse};
use crate::{ExitCode, output::diagnostic::Diagnostic};
use std::fmt::Write as _;

#[test]
fn folder_marketplace_paths_are_portable() {
    for path in [
        "/work/skills",
        "C:/work/skills",
        "./skills",
        "../skills",
        "../../team/skills",
    ] {
        let text = format!("[marketplaces]\nwork = {{ path = '{path}' }}\n");
        assert!(parse(&text).is_ok(), "{path}: {:?}", parse(&text));
    }
    for path in [
        "",
        ".",
        "skills",
        "~/skills",
        "./$SKILLS",
        "./%USERPROFILE%/skills",
        r"\\host\share",
        "//host/share",
        r"\\.\C:\skills",
        r"\\?\C:\skills",
        "C:skills",
        r".\skills",
        r"C:\work\skills",
    ] {
        let text = format!("[marketplaces]\nwork = {{ path = '{path}' }}\n");
        let error = parse(&text).unwrap_err();
        assert_eq!(
            error.problems[0].headline, "invalid marketplace folder path",
            "{path}"
        );
    }
    for text in [
        "[marketplaces.work]\npath = './skills'",
        "[marketplaces]\nwork = { path = './skills', url = 'https://example.org/marketplace.json' }",
    ] {
        assert!(parse(text).is_err());
    }
}

#[test]
fn executable_powers_tables_parse_validate_and_survive_edits() {
    for table in [
        "lsp.pyright",
        "monitor.watch",
        "module.\"code/mod.js\"",
        "setting.statusLine",
        "hooks.\"skills/x/SKILL.md:pre_tool_use:0:0\"",
    ] {
        let input = format!("[{table}]\nfs.read = ['~/state']\nenv = ['HOME'] # retained\n");
        parse(&input).unwrap();
        let mut doc = ManifestDoc::parse(&input).unwrap();
        doc.add_dependency("tool", &DependencySpec::default())
            .unwrap();
        assert!(doc.to_string().starts_with(&input));

        for (field, diagnostic) in [
            ("nenv = ['HOME']", "unknown manifest key"),
            ("exec = ['git --version']", "invalid powers entry"),
        ] {
            let error = parse(&format!("{input}{field}\n")).unwrap_err();
            assert!(error.to_string().contains(diagnostic), "{error}");
        }
    }
}

#[test]
fn executable_exclusions_allow_names_and_normalized_module_paths() {
    for selector in [
        "lsp:server",
        "monitor:watch",
        "module:code/mod.js",
        "setting:statusLine",
    ] {
        assert!(super::valid_without(selector), "{selector}");
    }
    for selector in [
        "lsp:",
        "monitor:a/b",
        "module:../mod.js",
        "module:./mod.js",
        "setting:bad key",
    ] {
        assert!(!super::valid_without(selector), "{selector}");
    }
}

#[test]
fn marketplaces_parse_and_survive_manifest_edits() {
    let input = concat!(
        "# Trusted repositories\r\n",
        "[marketplaces]\r\n",
        "official = 'https://github.com/example/catalog' # retained\r\n",
        "'tools.private' = 'ssh://git@example.org/team/tools/catalog.git'\r\n",
    );
    let manifest = parse(input).unwrap();
    assert_eq!(manifest.marketplaces.len(), 2);
    assert_eq!(
        manifest.marketplaces["official"],
        MarketplaceLocation::Git("https://github.com/example/catalog".to_owned())
    );
    assert_eq!(
        manifest.marketplaces["tools.private"],
        MarketplaceLocation::Git("ssh://git@example.org/team/tools/catalog.git".to_owned())
    );
    let mut doc = ManifestDoc::parse(input).unwrap();
    assert_eq!(doc.to_string(), input);
    doc.add_dependency("tool", &DependencySpec::default())
        .unwrap();
    assert!(doc.to_string().starts_with(input));
}

#[test]
fn omitted_marketplaces_default_to_empty() {
    assert!(
        parse("[dependencies]\nrepo = '*'\n")
            .unwrap()
            .marketplaces
            .is_empty()
    );
}

#[test]
fn url_marketplace_declarations_validate_before_resolution() {
    let manifest =
        parse("[marketplaces]\ntools = { url = 'https://example.org/catalog.json' }").unwrap();
    assert_eq!(
        manifest.marketplaces["tools"],
        MarketplaceLocation::Url("https://example.org/catalog.json".to_owned())
    );
    for (entry, cause, help) in [
        (
            "tools = { url = 'https://example.org/catalog.json', extra = true }",
            "`extra` is not allowed",
            "use one of: url",
        ),
        (
            "tools = { url = 'http://example.org/catalog.json' }",
            "must use HTTPS",
            "use an https marketplace URL",
        ),
        (
            "tools = { url = 'https://secret@example.org/catalog.json' }",
            "contains user information",
            "use `marketplaces.<name> = \"https://host/owner/repo\"`",
        ),
        (
            "tools = 'https://github.com/org/repo/catalog.json'",
            "requires an HTTPS or SSH Git URL",
            "{ url = \"https://host/path/marketplace.json\" }",
        ),
    ] {
        let diagnostic =
            Diagnostic::from(parse(&format!("[marketplaces]\n{entry}\n")).unwrap_err());
        assert_eq!(diagnostic.headline, "invalid ks.toml manifest");
        assert!(
            diagnostic.causes.iter().any(|line| line.contains(cause)),
            "{:?}",
            diagnostic.causes
        );
        assert!(
            diagnostic.help.iter().any(|line| line.contains(help)),
            "{:?}",
            diagnostic.help
        );
    }
    let expanded =
        parse("[marketplaces.tools]\nurl = 'https://example.org/catalog.json'").unwrap_err();
    assert!(Diagnostic::from(expanded).causes[0].contains("inline table"));
}

#[test]
fn marketplaces_report_invalid_names_and_urls() {
    let help = r#"use `marketplaces.<name> = "https://host/owner/repo"`"#;
    let invalid_url = "requires an HTTPS or SSH Git URL for a repository root";
    for (entry, cause) in [
        (
            "'bad+name' = 'https://github.com/org/repo'",
            "marketplaces.\"bad+name\": invalid marketplace name: \
             `bad+name` does not match `[a-z0-9][a-z0-9._-]*`",
        ),
        (
            "repo = 'https://secret@github.com/org/repo'",
            "marketplaces.repo: credentials in the git URL: the marketplace Git URL carries credentials",
        ),
        (
            "repo = 'ssh://git:secret@example.org/org/repo'",
            "marketplaces.repo: credentials in the git URL: the marketplace Git URL carries credentials",
        ),
        (
            "repo = 'https://github.com/org/repo?subdir=plugins'",
            "marketplaces.repo: invalid marketplace Git URL: the Git URL cannot contain a query or fragment",
        ),
        (
            "repo = 'https://github.com/org/repo#branch'",
            "marketplaces.repo: invalid marketplace Git URL: the Git URL cannot contain a query or fragment",
        ),
    ] {
        assert_marketplaces_diagnostic(&format!("[marketplaces]\n{entry}\n"), cause, help);
    }

    for url in [
        "https://github.com/org/repo/plugins",
        "ssh://git@GITLAB.COM.:22/org/repo/plugins",
        "http://github.com/org/repo",
        "-https://github.com/org/repo",
        "",
    ] {
        assert_marketplaces_diagnostic(
            &format!("[marketplaces]\nrepo = '{url}'\n"),
            &format!("marketplaces.repo: invalid marketplace Git URL: {invalid_url}"),
            help,
        );
    }
}

#[test]
fn marketplaces_allow_at_most_64_entries() {
    let mut input = String::from("[marketplaces]\n");
    for index in 0..64 {
        writeln!(
            input,
            "repo-{index} = 'https://example.org/org/repo-{index}'"
        )
        .unwrap();
    }
    parse(&input).unwrap();
    input.push_str("extra = 'https://example.org/org/extra'\n");
    assert_marketplaces_diagnostic(
        &input,
        "marketplaces: too many marketplaces: the table has 65 entries and allows at most 64",
        "keep at most 64 entries in `[marketplaces]`",
    );
}

#[test]
fn marketplaces_reject_values_other_than_a_git_string_or_location_table() {
    assert_marketplaces_diagnostic(
        "[marketplaces]\nrepo = 42\n",
        "marketplaces.repo: invalid TOML manifest: TOML error at line 2, column 8: \
         invalid type: integer `42`, expected a Git URL string or a table with a `url` or `path` key",
        r#"use `marketplaces.<name> = "https://host/owner/repo"`"#,
    );
}

fn assert_marketplaces_diagnostic(input: &str, cause: &str, help: &str) {
    let diagnostic = Diagnostic::from(parse(input).unwrap_err());
    assert_eq!(diagnostic.headline, "invalid ks.toml manifest", "{input}");
    assert_eq!(diagnostic.causes, [cause], "{input}");
    assert_eq!(diagnostic.help, [help], "{input}");
    assert_eq!(diagnostic.code, ExitCode::Failure);
}
#[test]
fn registry_dependencies_round_trip_without_losing_comments() {
    let mut document =
        super::ManifestDoc::parse("[dependencies]\nalpha = { version = '^1' } # keep\n").unwrap();
    let spec = super::DependencySpec {
        version: Some("^1".parse().unwrap()),
        registry: Some("team/alpha".into()),
        ..Default::default()
    };
    document.add_dependency("alpha", &spec).unwrap();
    let text = document.to_string();
    assert!(text.contains("# keep"));
    let parsed = super::parse(&text).unwrap();
    assert_eq!(
        parsed.dependencies["alpha"],
        super::Dependency::Table(Box::new(spec))
    );
}

#[test]
fn registry_dependency_requires_a_matching_name_and_no_git_options() {
    for (dependency, cause) in [
        ("registry = 'team/beta'", "does not match"),
        ("registry = 'Team/alpha'", "invalid registry owner"),
        (
            "registry = 'team/alpha', git = 'https://github.com/team/alpha'",
            "conflicting dependency sources",
        ),
        (
            "registry = 'team/alpha', path = './alpha'",
            "conflicting dependency sources",
        ),
        (
            "registry = 'team/alpha', marketplace = 'tools'",
            "conflicting dependency sources",
        ),
        (
            "registry = 'team/alpha', subdir = 'alpha', git = 'https://github.com/team/alpha'",
            "registry dependency cannot use Git options",
        ),
        (
            "registry = 'team/alpha', rev = 'abcd'",
            "registry dependency cannot use Git options",
        ),
        (
            "registry = 'team/alpha', branch = 'main'",
            "registry dependency cannot use Git options",
        ),
        (
            "registry = 'team/alpha', tag = 'v1'",
            "registry dependency cannot use Git options",
        ),
    ] {
        let manifest = format!("[dependencies]\nalpha = {{ {dependency} }}");
        let error = super::parse(&manifest).err().unwrap();
        let diagnostic = crate::output::diagnostic::Diagnostic::from(error);
        assert!(
            diagnostic.causes.join(" ").contains(cause),
            "{:?}",
            diagnostic.causes
        );
    }
}
