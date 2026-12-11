use knacksack::manifest::{Dependency, DependencySpec, ManifestDoc, ManifestError, parse};
use knacksack::output::diagnostic::Diagnostic;
use semver::Version;

#[test]
fn accepts_package_only_and_dependencies_only() {
    let package = parse("[package]\nname = 'a.tools_01-local'\nversion = '1.2.3'\n").unwrap();
    let package = package.package.unwrap();
    assert_eq!(package.name, "a.tools_01-local");
    assert_eq!(package.version, Version::new(1, 2, 3));

    let manifest = parse("[dependencies]\na = '^7'\nb = '*'\n").unwrap();
    assert!(manifest.package.is_none());
    let Dependency::Version(requirement) = &manifest.dependencies["a"] else {
        panic!("expected a version requirement");
    };
    assert!(requirement.matches(&Version::new(7, 9, 0)));
}

#[test]
fn checks_package_name_and_semver() {
    for name in ["a".repeat(64), "0".to_owned()] {
        parse(&format!("[package]\nname = '{name}'\nversion = '1.0.0'\n")).unwrap();
    }
    for name in ["", "_bad", "Upper", "a+b", "é", &"a".repeat(65)] {
        assert_eq!(
            parse(&format!("[package]\nname = '{name}'\nversion = '1.0.0'\n"))
                .unwrap_err()
                .problems[0]
                .table,
            "package"
        );
    }
    assert!(parse("[package]\nname = 'alpha'\nversion = '1.0'\n").is_err());
    assert!(parse("[dependencies]\nx = 'any'\n").is_err());
    assert!(parse("[dependencies]\nx = { version = 'any' }\n").is_err());
}

#[test]
fn validates_sources_pins_subdir_and_git_version() {
    for valid in [
        "version = '^7'",
        "git = 'url', version = '^7', subdir = 'tools'",
        "git = 'url', rev = 'abc', version = '*'",
        "git = 'url', branch = 'dev'",
        "marketplace = 'tools', tag = 'v7'",
        "marketplace = 'tools', rev = 'abc', version = '^7'",
        "path = './local'",
    ] {
        parse(&format!("[dependencies]\nx = {{ {valid} }}\n")).unwrap();
    }
    for (invalid, headline, cause, help) in [
        (
            "git = 'url', path = './local'",
            "conflicting dependency sources",
            "only one of `git`, `marketplace`, and `path` can be set",
            "keep the source you want to use and remove the others",
        ),
        (
            "git = 'url', rev = 'abc', branch = 'dev'",
            "conflicting dependency pins",
            "only one of `rev`, `branch`, and `tag` can be set",
            "keep the pin you want to use and remove the others",
        ),
        (
            "path = './local', tag = 'v7'",
            "dependency pin requires a remote source",
            "`rev`, `branch`, and `tag` require `git` or `marketplace`",
            "remove the pin or use a `git` or `marketplace` source",
        ),
        (
            "marketplace = 'tools', subdir = 'plugin'",
            "dependency subdirectory requires a git source",
            "`subdir` requires `git`",
            "remove `subdir` or use a `git` source",
        ),
        (
            "git = 'url', version = '^7', tag = 'v7'",
            "conflicting git version and pin",
            "a pinned git dependency can only use `version = \"*\"`",
            "remove the pin or change the version to `*`",
        ),
    ] {
        let error = parse(&format!("[dependencies]\nx = {{ {invalid} }}\n")).unwrap_err();
        let problem = &error.problems[0];
        assert_eq!(problem.table, "dependencies.x");
        assert_eq!(problem.headline, headline);
        assert_eq!(problem.cause, cause);
        assert_eq!(problem.help, help);
    }
}

#[test]
fn validates_without_selectors() {
    parse("[dependencies]\nx = { without = ['hooks', 'agents', 'commands', 'skills/tool', 'mcp:server', 'hooks:pre-task'] }\n").unwrap();
    for invalid in [
        "skill/tool",
        "skills/",
        "skills/a/b",
        "mcp:",
        "hooks: ",
        "mcp:a:b",
        "",
    ] {
        let error = parse(&format!(
            "[dependencies]\nx = {{ without = ['{invalid}'] }}\n"
        ))
        .unwrap_err();
        assert_eq!(error.problems[0].headline, "invalid `without` entry");
    }
}

#[test]
fn validates_agent_lists_and_powers() {
    let manifest = parse(
        r#"agents = ['claude', 'codex']
[package]
name = 'tools'
version = '1.0.0'
agents = ['claude']
[dependencies]
x = { agents = ['codex'] }
[hooks.pre]
fs.read = ['~/.config', '/etc/app', './inputs', '.\inputs', 'D:\work', './x..y']
fs.write = ['./outputs']
net = ['example.com']
env = ['HOME']
exec = ['git']
[mcp.service]
"#,
    )
    .unwrap();
    assert_eq!(manifest.agents.unwrap().len(), 2);
    assert_eq!(manifest.hooks["pre"].fs.read.len(), 6);
    assert!(manifest.mcp["service"].exec.is_empty());
    assert!(parse("agents = ['other']\n").is_err());

    for field in ["fs.read", "fs.write", "net", "env", "exec"] {
        let error = parse(&format!("[mcp.service]\n{field} = [' ']\n")).unwrap_err();
        assert_eq!(error.problems[0].table, "mcp.service");
        assert_eq!(error.problems[0].headline, "empty powers entry");
    }
    for invalid in [
        "unrooted",
        "../out",
        "./one/../two",
        r"D:\one\..\two",
        "1:/path",
    ] {
        let error = parse(&format!("[hooks.pre]\nfs.read = ['{invalid}']\n")).unwrap_err();
        assert_eq!(error.problems[0].headline, "invalid filesystem powers path");
    }
}

#[test]
fn diagnoses_unknown_fields_at_each_level_and_limits_suggestions() {
    let error = parse(
        "agent = []\nfaraway = 1\n[package]\nname = 'x'\nversion = '1.0.0'\nlicence = 'MIT'\n[dependencies]\nx = { versio = '*' }\n[hooks.pre]\nnett = []\n[mcp.quoted]\nfs.raed = []\n",
    )
    .unwrap_err();
    let expected = [
        ("ks.toml", "agents"),
        ("package", "license"),
        ("dependencies.x", "version"),
        ("hooks.pre", "net"),
        ("mcp.quoted.fs", "read"),
    ];
    assert_eq!(error.problems.len(), expected.len() + 1);
    for (table, key) in expected {
        assert!(
            error
                .problems
                .iter()
                .any(|p| { p.table == table && p.help == format!("did you mean `{key}`?") })
        );
    }
    assert!(
        error
            .problems
            .iter()
            .any(|p| p.cause.contains("faraway") && !p.help.contains("did you mean"))
    );
}

#[test]
fn reports_duplicate_keys_with_line_and_column() {
    let error = parse("[dependencies]\nx = '*'\nx = '^7'\n").unwrap_err();
    let problem = &error.problems[0];
    assert!(problem.cause.contains("duplicate key"));
    assert!(problem.cause.contains("line 3, column 1"));
}

#[test]
fn validates_again_after_in_memory_changes_and_converts_all_problems() {
    let mut manifest =
        parse("[dependencies]\nx = { git = 'url' }\ny = { path = './local' }\n").unwrap();
    let Dependency::Table(x) = manifest.dependencies.get_mut("x").unwrap() else {
        panic!()
    };
    x.marketplace = Some("tools".into());
    let Dependency::Table(y) = manifest.dependencies.get_mut("y").unwrap() else {
        panic!()
    };
    y.branch = Some("dev".into());
    let error: ManifestError = manifest.validate().unwrap_err();
    assert_eq!(error.problems.len(), 2);
    let diagnostic = Diagnostic::from(error);
    assert_eq!(diagnostic.headline, "invalid ks.toml manifest");
    assert_eq!(diagnostic.causes.len(), 2);
    assert!(diagnostic.causes[0].contains("dependencies.x"));
    assert!(diagnostic.causes[1].contains("dependencies.y"));
    assert_eq!(diagnostic.help.len(), 2);
}

const MANIFEST: &str = r#"# Project notes
agents  = [ 'claude' ] # target

# Package notes
[package] # package header
name='tools'
version  = '1.2.3' # keep this comment

# Dependencies notes
[dependencies]
# first dependency
'first'  = '^1' # first tail
# second dependency
second = "*" # second tail

# Hook notes
[hooks.pre]
exec = [ 'git' ] # command

# Server notes
[mcp.srv]
env = ['HOME'] # variable
"#;

fn assert_edit(doc: &ManifestDoc, expected: &str) {
    let text = doc.to_string();
    assert_eq!(text, expected);
    parse(&text).unwrap();
}

#[test]
fn edits_existing_dependencies_and_version_in_place() {
    let mut doc = ManifestDoc::parse(MANIFEST).unwrap();
    assert_edit(&doc, MANIFEST);

    let version_only = DependencySpec {
        version: Some("^2".parse().unwrap()),
        ..Default::default()
    };
    let updated = MANIFEST.replace("'first'  = '^1'", "'first'  = '^2'");
    doc.add_dependency("first", &version_only);
    assert_edit(&doc, &updated);

    let git = DependencySpec {
        git: Some("https://example.com/tools".into()),
        ..Default::default()
    };
    let updated = updated.replace(
        "second = \"*\" # second tail\n",
        "second = \"*\" # second tail\nthird = { git = \"https://example.com/tools\" }\n",
    );
    doc.add_dependency("third", &git);
    assert_edit(&doc, &updated);

    let updated = updated.replace("version  = '1.2.3'", "version  = '2.0.0'");
    doc.set_package_version(&Version::new(2, 0, 0));
    assert_edit(&doc, &updated);

    assert!(doc.remove_dependency("first"));
    assert_edit(
        &doc,
        &updated.replace("# first dependency\n'first'  = '^2' # first tail\n", ""),
    );
    assert!(!doc.remove_dependency("missing"));
}

#[test]
fn adds_a_missing_dependencies_section() {
    let input = "# package\n[package]\nname = 'pkg'\nversion = '1.0.0'\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    doc.add_dependency(
        "tool",
        &DependencySpec {
            version: Some("*".parse().unwrap()),
            ..Default::default()
        },
    );
    assert_edit(&doc, &format!("{input}\n[dependencies]\ntool = \"*\"\n"));
}

#[test]
fn replaces_table_values_with_inline_tables_while_preserving_key_order() {
    let input = "[dependencies]\nfirst = { path = './old' } # old path\nsecond = '*'\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    doc.add_dependency(
        "first",
        &DependencySpec {
            path: Some("./new".into()),
            ..Default::default()
        },
    );
    assert_edit(&doc, &input.replace("'./old'", "'./new'"));
}

#[test]
fn preserves_crlf_and_missing_final_newline() {
    let input = "# package\r\n[package]\r\nname = 'pkg'\r\nversion = '1.0.0' # tail";
    let mut doc = ManifestDoc::parse(input).unwrap();
    assert_edit(&doc, input);
    doc.set_package_version(&Version::new(2, 0, 0));
    assert_edit(&doc, &input.replace("1.0.0", "2.0.0"));
}

#[test]
fn edits_inline_and_dotted_dependency_sections() {
    for input in [
        "dependencies = { alpha = '*' }\n",
        "dependencies.alpha = '*'\n",
    ] {
        let mut doc = ManifestDoc::parse(input).unwrap();
        let version = DependencySpec {
            version: Some("^1".parse().unwrap()),
            ..Default::default()
        };
        doc.add_dependency("alpha", &version);
        assert_edit(&doc, &input.replace("'*'", "'^1'"));
        doc.add_dependency("beta", &version);
        let edited = parse(&doc.to_string()).unwrap();
        assert_eq!(edited.dependencies.len(), 2);
        assert!(doc.remove_dependency("alpha"));
        assert_eq!(parse(&doc.to_string()).unwrap().dependencies.len(), 1);
    }
}

#[test]
fn editing_one_array_entry_preserves_other_entries_and_comments() {
    let input = "[dependencies]\nx = { without = [\n  'hooks', # keep\n  'skills/old',\n] }\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    doc.add_dependency(
        "x",
        &DependencySpec {
            without: vec!["hooks".into(), "skills/new".into()],
            ..Default::default()
        },
    );
    assert_edit(&doc, &input.replace("skills/old", "skills/new"));
}

#[test]
fn editing_does_not_discard_unknown_keys_in_other_sections() {
    let input = "[package]\nname = 'pkg'\nversion = '1.0.0'\n\n[unknown]\n'x'='y' # untouched\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    doc.set_package_version(&Version::new(2, 0, 0));
    assert_eq!(doc.to_string(), input.replace("1.0.0", "2.0.0"));
}
