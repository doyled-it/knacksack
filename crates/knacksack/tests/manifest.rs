use knacksack::manifest::{Dependency, DependencySpec, ManifestDoc, ManifestError, parse};
use knacksack::output::diagnostic::Diagnostic;
use semver::Version;

#[test]
fn rejected_dependency_edits_leave_the_original_text() {
    let input = "[dependencies]\r\n# retained\r\nvalid = '*'\r\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    let valid: semver::VersionReq = "^2".parse().unwrap();
    let invalid = semver::VersionReq {
        comparators: vec![valid.comparators[0].clone(); 33],
    };
    for (name, spec, cause) in [
        ("Bad", DependencySpec::default(), "invalid dependency name"),
        (
            "valid",
            DependencySpec {
                git: Some("https://example.org/repo".into()),
                path: Some("local".into()),
                ..Default::default()
            },
            "source",
        ),
        (
            "valid",
            DependencySpec {
                version: Some(invalid),
                ..Default::default()
            },
            "requirement",
        ),
    ] {
        let diagnostic = Diagnostic::from(doc.add_dependency(name, &spec).unwrap_err());
        assert!(
            diagnostic
                .causes
                .iter()
                .chain(&diagnostic.help)
                .any(|line| line.contains(cause)),
            "{:?}",
            diagnostic.causes
        );
        assert_eq!(doc.to_string(), input);
    }
}

#[test]
fn accepts_named_command_and_agent_exclusions() {
    let manifest = parse(
        "[dependencies]\ndemo = { path = 'demo', without = ['commands/omit', 'agents/omit'] }\n",
    )
    .unwrap();
    let Dependency::Table(spec) = &manifest.dependencies["demo"] else {
        panic!("expected a dependency table");
    };
    assert_eq!(spec.without, ["commands/omit", "agents/omit"]);
}

#[test]
fn rejected_version_edit_leaves_the_original_text() {
    let input = "[package]\nname = 'Bad'\nversion = '1.0.0'\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    let diagnostic = Diagnostic::from(doc.set_package_version(&Version::new(2, 0, 0)).unwrap_err());
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|line| line.contains("invalid package name"))
    );
    assert_eq!(doc.to_string(), input);
}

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
        "git = 'https://example.org/repo', version = '^7', subdir = 'tools'",
        "git = 'https://example.org/repo', rev = 'abc', version = '*'",
        "git = 'https://example.org/repo', branch = 'dev'",
        "marketplace = 'tools', tag = 'v7'",
        "marketplace = 'tools', rev = 'abc', version = '^7'",
        "path = './local'",
    ] {
        parse(&format!("[dependencies]\nx = {{ {valid} }}\n")).unwrap();
    }
    for (invalid, headline, cause, help) in [
        (
            "git = 'https://example.org/repo', path = './local'",
            "conflicting dependency sources",
            "only one of `git`, `marketplace`, and `path` can be set",
            "keep the source you want to use and remove the others",
        ),
        (
            "git = 'https://example.org/repo', rev = 'abc', branch = 'dev'",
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
            "git = 'https://example.org/repo', version = '^7', tag = 'v7'",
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
    parse("[dependencies]\nx = { without = ['hooks', 'agents', 'commands', 'skills/tool', 'mcp:server', 'hook:pre_task'] }\n").unwrap();
    for invalid in [
        "skill/tool",
        "skills/",
        "skills/a/b",
        "mcp:",
        "hooks: ",
        "hooks:session_start",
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
fn hook_exclusions_suggest_the_snake_case_event() {
    let error = parse("[dependencies]\nx = { without = ['hook:SessionStart'] }\n").unwrap_err();
    assert_eq!(
        error.problems[0].help,
        "write `hook:session_start` with the event in snake_case"
    );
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
        "~user/inputs",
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
fn powers_entries_must_be_plain_short_and_few() {
    let quoted = |entry: &str| {
        let mut out = String::from("\"");
        for ch in entry.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                ch if ch.is_ascii() && !ch.is_control() => out.push(ch),
                ch => out.push_str(&format!("\\U{:08x}", ch as u32)),
            }
        }
        out + "\""
    };
    let headline = |field: &str, entry: &str| {
        let table = if field.starts_with("fs.") {
            "hooks.pre"
        } else {
            "mcp.service"
        };
        let section = format!("[{table}]\n{field} = [{}]\n", quoted(entry));
        parse(&section)
            .err()
            .map(|error| error.problems[0].headline.clone())
    };
    // Accepted: ordinary entries, including a space in a path.
    for (field, entry) in [
        ("fs.read", "~/Library/Application Support/tool"),
        ("fs.write", "./out"),
        ("net", "api.example.com:8443"),
        ("net", "*.example.com"),
        ("env", "HOME"),
        ("env", "_PRIVATE1"),
        ("exec", "git"),
    ] {
        assert_eq!(headline(field, entry), None, "{field} {entry}");
    }
    // Refused: text that hides, reorders, or poses as prose.
    for (field, entry) in [
        ("fs.read", "~/a\u{202e}b"),
        ("fs.read", "~/a`b"),
        ("fs.write", "~/a\"b"),
        ("net", "api.example.com, nothing else"),
        ("net", "ex\u{430}mple.com"),
        ("net", "a\u{200d}b.example"),
        ("env", "HOME PATH"),
        ("env", "1HOME"),
        ("env", "HOME`"),
        ("exec", "git (sandboxed)"),
        ("exec", "git\u{a0}push"),
        ("exec", "it's"),
    ] {
        assert_eq!(
            headline(field, entry).as_deref(),
            Some("invalid powers entry"),
            "{field} {entry:?}"
        );
    }
    let long = "x".repeat(knacksack::powers::MAX_POWER_ENTRY_BYTES + 1);
    assert_eq!(
        headline("exec", &long).as_deref(),
        Some("powers entry too long")
    );
    let many: Vec<_> = (0..=knacksack::powers::MAX_POWER_ENTRIES)
        .map(|index| format!("'V{index:03}'"))
        .collect();
    let error = parse(&format!("[hooks.pre]\nenv = [{}]\n", many.join(","))).unwrap_err();
    assert_eq!(error.problems[0].headline, "too many powers entries");
    let big: Vec<_> = (0..30)
        .map(|index| format!("'{index:03}{}'", "y".repeat(120)))
        .collect();
    let error = parse(&format!(
        "[hooks.pre]\nexec = [{0}]\nnet = [{0}]\nenv = [{0}]\n",
        big.join(",")
    ))
    .unwrap_err();
    assert!(
        error
            .problems
            .iter()
            .any(|problem| problem.headline == "powers table too large")
    );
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
    let mut manifest = parse(
        "[dependencies]\nx = { git = 'https://example.org/repo' }\ny = { path = './local' }\n",
    )
    .unwrap();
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
    let updated = MANIFEST.replace("'first'  = '^1'", "'first' = '^2'");
    doc.add_dependency("first", &version_only).unwrap();
    assert_edit(&doc, &updated);

    let git = DependencySpec {
        git: Some("https://example.com/tools".into()),
        ..Default::default()
    };
    let updated = updated.replace(
        "second = \"*\" # second tail\n",
        "second = \"*\" # second tail\nthird = { git = \"https://example.com/tools\" }\n",
    );
    doc.add_dependency("third", &git).unwrap();
    assert_edit(&doc, &updated);

    let updated = updated.replace("version  = '1.2.3'", "version  = '2.0.0'");
    doc.set_package_version(&Version::new(2, 0, 0)).unwrap();
    assert_edit(&doc, &updated);

    assert!(doc.remove_dependency("first").unwrap());
    assert_edit(&doc, &updated.replace("'first' = '^2' # first tail\n", ""));
    assert!(!doc.remove_dependency("missing").unwrap());
}

#[test]
fn appending_an_inline_exclusion_preserves_spacing_at_the_closing_brace() {
    for closing_space in [" ", ""] {
        let input = format!(
            "[dependencies]\nhooky  = {{ git = 'https://example.test/hooky.git', version = \"^1.0.4\"{closing_space}}} # keep\n"
        );
        let mut doc = ManifestDoc::parse(&input).unwrap();
        let Dependency::Table(mut spec) =
            parse(&input).unwrap().dependencies.remove("hooky").unwrap()
        else {
            panic!("expected an inline dependency table");
        };
        spec.without.push("hook:session_start".into());
        doc.add_dependency("hooky", &spec).unwrap();
        assert_edit(
            &doc,
            &format!(
                "[dependencies]\nhooky  = {{ git = 'https://example.test/hooky.git', version = \"^1.0.4\", without = [\"hook:session_start\"]{closing_space}}} # keep\n"
            ),
        );
    }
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
    )
    .unwrap();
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
    )
    .unwrap();
    assert_edit(&doc, &input.replace("'./old'", "'./new'"));
}

#[test]
fn preserves_crlf_and_missing_final_newline() {
    let input = "# package\r\n[package]\r\nname = 'pkg'\r\nversion = '1.0.0' # tail";
    let mut doc = ManifestDoc::parse(input).unwrap();
    assert_edit(&doc, input);
    doc.set_package_version(&Version::new(2, 0, 0)).unwrap();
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
        doc.add_dependency("alpha", &version).unwrap();
        assert_edit(&doc, &input.replace("'*'", "'^1'"));
        doc.add_dependency("beta", &version).unwrap();
        let edited = parse(&doc.to_string()).unwrap();
        assert_eq!(edited.dependencies.len(), 2);
        assert!(doc.remove_dependency("alpha").unwrap());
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
    )
    .unwrap();
    assert_edit(&doc, &input.replace("skills/old", "skills/new"));
}

#[test]
fn editing_rejects_unknown_keys_and_preserves_the_original_text() {
    let input = "[package]\nname = 'pkg'\nversion = '1.0.0'\n\n[unknown]\n'x'='y' # untouched\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    let diagnostic = Diagnostic::from(doc.set_package_version(&Version::new(2, 0, 0)).unwrap_err());
    assert!(
        diagnostic
            .causes
            .iter()
            .any(|line| line.contains("unknown manifest key"))
    );
    assert_eq!(doc.to_string(), input);
}

#[test]
fn reports_all_requested_source_and_pin_conflicts() {
    for (spec, headline) in [
        (
            "marketplace = 'tools', git = 'https://example.org/repo'",
            "conflicting dependency sources",
        ),
        (
            "marketplace = 'tools', path = './local'",
            "conflicting dependency sources",
        ),
        (
            "marketplace = 'tools', rev = 'abc', tag = 'v7'",
            "conflicting dependency pins",
        ),
        (
            "marketplace = 'tools', rev = 'abc', branch = 'dev', tag = 'v7'",
            "conflicting dependency pins",
        ),
        (
            "path = './local', subdir = 'plugin'",
            "dependency subdirectory requires a git source",
        ),
    ] {
        let error = parse(&format!("[dependencies]\nx = {{ {spec} }}\n")).unwrap_err();
        assert_eq!(error.problems.len(), 1);
        assert_eq!(error.problems[0].headline, headline);
    }
}

#[test]
fn dependencies_accumulate_problems_and_quote_dotted_names() {
    let error =
        parse("[dependencies]\n'a.b' = { path = '../outside', subdir = 'plugin' }\n").unwrap_err();
    assert_eq!(error.problems.len(), 2);
    assert!(
        error
            .problems
            .iter()
            .all(|p| p.table == r#"dependencies."a.b""#)
    );
    assert!(
        error
            .problems
            .iter()
            .any(|p| p.headline == "dependency subdirectory requires a git source")
    );
    assert!(
        error
            .problems
            .iter()
            .any(|p| p.help.contains("inside the manifest directory"))
    );

    let error = parse("[hooks.'a.b']\nunknown = []\n").unwrap_err();
    assert_eq!(error.problems[0].table, r#"hooks."a.b""#);
}

#[test]
fn validates_dependency_names_and_source_inputs() {
    for name in ["0.a-b_c", &"a".repeat(64)] {
        parse(&format!("[dependencies]\n'{name}' = {{ git = 'https://example.org/repo', subdir = './plugins//tool/' }}\n")).unwrap();
    }
    for name in ["", "Upper", "_local", "a+b", &"a".repeat(65)] {
        let error = parse(&format!("[dependencies]\n'{name}' = '*'\n")).unwrap_err();
        assert_eq!(error.problems[0].headline, "invalid dependency name");
    }
    for (spec, headline, help) in [
        (
            "git = 'http://example.org/repo'",
            "invalid Git source",
            "change `http://` to `https://` in the Git URL",
        ),
        (
            "git = 'https://example.org/repo', subdir = './'",
            "invalid Git source subdirectory",
            "or omit it",
        ),
        (
            "path = '/repo'",
            "invalid path dependency",
            "inside the manifest directory",
        ),
    ] {
        let error = parse(&format!("[dependencies]\nx = {{ {spec} }}\n")).unwrap_err();
        assert_eq!(error.problems[0].headline, headline);
        assert!(error.problems[0].help.contains(help));
    }
}

#[test]
fn rejects_duplicate_agents_in_each_location() {
    for (input, table) in [
        ("agents = ['claude', 'codex', 'claude']\n", "ks.toml"),
        (
            "[package]\nname='tool'\nversion='1.0.0'\nagents=['codex','codex']\n",
            "package",
        ),
        (
            "[dependencies]\na={ agents=['codex','codex'] }\n",
            "dependencies.a",
        ),
    ] {
        let error = parse(input).unwrap_err();
        assert_eq!(error.problems[0].table, table);
        assert_eq!(error.problems[0].headline, "duplicate agent");
    }
}

#[test]
fn serde_errors_explain_the_key_type_and_toml_location() {
    for (input, key, expected, location) in [
        (
            "[dependencies]\nx = 'any'\n",
            "dependencies.x",
            "a semver requirement string",
            "line 2, column 5",
        ),
        (
            "[dependencies.x]\nversion = 'any'\n",
            "dependencies.x.version",
            "a semver requirement string",
            "line 2, column 11",
        ),
        (
            "[dependencies.x]\ngit = 12\n",
            "dependencies.x.git",
            "a string",
            "line 2, column 7",
        ),
        (
            "[hooks.pre]\nnet = [12]\n",
            "hooks.pre.net",
            "a string",
            "line 2, column 8",
        ),
        (
            "[mcp.'srv.name']\nenv = [false]\n",
            r#"mcp."srv.name".env"#,
            "a string",
            "line 2, column 8",
        ),
    ] {
        let error = parse(input).unwrap_err();
        assert_eq!(error.problems.len(), 1);
        let problem = &error.problems[0];
        assert!(problem.cause.contains(location), "{problem:?}");
        assert!(problem.help.contains(key), "{problem:?}");
        assert!(problem.help.contains(expected), "{problem:?}");
    }
}

#[test]
fn adds_a_missing_dependencies_section_in_crlf() {
    let input = "[package]\r\nname = 'pkg'\r\nversion = '1.0.0'\r\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    let spec = DependencySpec {
        version: Some("^2".parse().unwrap()),
        ..Default::default()
    };
    doc.add_dependency("x", &spec).unwrap();
    assert_edit(
        &doc,
        &format!("{input}\r\n[dependencies]\r\nx = \"^2\"\r\n"),
    );
}

#[test]
fn preserves_bom_and_multiline_strings_with_uniform_line_endings() {
    let input =
        "[package]\nname = 'pkg'\nversion = '1.0.0'\ndescription = \"\"\"\none\ntwo\"\"\"\n";
    for input in [input.to_owned(), input.replace('\n', "\r\n")] {
        for bom in ["", "\u{feff}"] {
            let input = format!("{bom}{input}");
            let mut doc = ManifestDoc::parse(&input).unwrap();
            assert_eq!(doc.to_string(), input);
            doc.set_package_version(&Version::new(2, 0, 0)).unwrap();
            assert_eq!(doc.to_string(), input.replace("1.0.0", "2.0.0"));
        }
    }
}

#[test]
fn no_op_round_trip_keeps_interleaved_dotted_keys_in_input_order() {
    for newline in ["\n", "\r\n"] {
        let input = [
            "\u{feff}dependencies.one = '*'",
            "agents = ['claude']",
            "dependencies.two = '^2'",
        ]
        .join(newline);
        assert_eq!(ManifestDoc::parse(&input).unwrap().to_string(), input);
    }
}

#[test]
fn removing_a_dotted_dependency_does_not_move_surrounding_entries() {
    let input = "dependencies.one = '*'\nagents = ['claude']\n# keep\ndependencies.two = '^2'\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    assert!(doc.remove_dependency("two").unwrap());
    assert_edit(
        &doc,
        "dependencies.one = '*'\nagents = ['claude']\n# keep\n",
    );
}

#[test]
fn rejects_mixed_endings_and_incompatible_edit_sections() {
    let error = ManifestDoc::parse("[dependencies]\r\nx = '*'\n").unwrap_err();
    assert_eq!(
        Diagnostic::from(error).help,
        ["convert the file to one line ending, then retry"]
    );
    let mut doc = ManifestDoc::parse("dependencies = false\n").unwrap();
    let spec = DependencySpec::default();
    for error in [
        doc.add_dependency("x", &spec).unwrap_err(),
        doc.remove_dependency("x").unwrap_err(),
    ] {
        let diagnostic = Diagnostic::from(error);
        assert!(
            diagnostic
                .causes
                .iter()
                .any(|c| c.contains("dependencies") && c.contains("table"))
        );
    }
    let error = doc.set_package_version(&Version::new(2, 0, 0)).unwrap_err();
    assert_eq!(
        Diagnostic::from(error).help,
        ["add a `[package]` table with a name and version"]
    );
    assert_eq!(doc.to_string(), "dependencies = false\n");
}

#[test]
fn replaces_standard_tables_in_place_and_separates_new_sections() {
    let input = "[dependencies.x] # keep the header\ngit = 'https://example.org/repo'\nversion  = '^1' # keep the field\n";
    let mut doc = ManifestDoc::parse(input).unwrap();
    let spec = DependencySpec {
        version: Some("^2".parse().unwrap()),
        ..Default::default()
    };
    doc.add_dependency("x", &spec).unwrap();
    let expected = "[dependencies.x] # keep the header\nversion  = '^2' # keep the field\n";
    assert_edit(&doc, expected);

    doc.add_dependency("y", &spec).unwrap();
    assert_edit(&doc, &format!("{expected}\n[dependencies]\ny = \"^2\"\n"));
}

#[test]
fn replacing_an_inline_table_with_a_version_normalizes_equals_spacing() {
    let mut doc = ManifestDoc::parse("[dependencies]\nx  ={version='^1'} # tail\n").unwrap();
    let spec = DependencySpec {
        version: Some("^2".parse().unwrap()),
        ..Default::default()
    };
    doc.add_dependency("x", &spec).unwrap();
    assert_edit(&doc, "[dependencies]\nx = \"^2\" # tail\n");
}

#[test]
fn removing_the_last_dependency_keeps_the_section_and_its_comment() {
    for (input, expected) in [
        (
            "[dependencies]\n# keep\nx = '*' # remove\n",
            "[dependencies]\n# keep\n",
        ),
        (
            "[dependencies]\n# keep\nx = '*'\n[hooks.pre]\n",
            "[dependencies]\n# keep\n[hooks.pre]\n",
        ),
        ("[dependencies]\n# keep\nx = '*'", "[dependencies]\n# keep"),
        (
            "[dependencies]\n# keep\n[dependencies.x] # remove\npath = './here'\n\n[hooks.pre]\n",
            "[dependencies]\n# keep\n\n[hooks.pre]\n",
        ),
    ] {
        let mut doc = ManifestDoc::parse(input).unwrap();
        assert!(doc.remove_dependency("x").unwrap());
        assert_edit(&doc, expected);
    }
}

#[test]
fn accepts_marketplace_metadata_and_local_plugins_alongside_other_tables() {
    let input = "[package]\nname = 'local'\nversion = '1.2.3'\n\
        [marketplace]\nname = 'catalog'\nowner = 'Example'\ndescription = 'Local tools'\n\
        [[marketplace.plugin]]\npath = './plugins//local/'\n";
    let manifest = parse(input).unwrap();
    assert!(manifest.package.is_some());
    let marketplace = manifest.marketplace.unwrap();
    assert_eq!(marketplace.name, "catalog");
    assert_eq!(marketplace.owner, "Example");
    assert_eq!(marketplace.description.as_deref(), Some("Local tools"));
    assert_eq!(
        marketplace.plugin[0],
        knacksack::manifest::MarketplacePlugin::Local {
            path: "./plugins//local/".into(),
        }
    );
    let empty = parse("[marketplace]\nname = 'catalog'\nowner = 'Example'\n").unwrap();
    assert!(empty.marketplace.unwrap().plugin.is_empty());
}

#[test]
fn market_validation_reports_invalid_metadata_and_nonlocal_paths() {
    for path in [
        "",
        ".",
        "/plugins/x",
        "C:/plugins/x",
        "plugins/../x",
        "https://example.org/x",
    ] {
        let input = format!(
            "[marketplace]\nname = 'Upper'\nowner = '  '\n[[marketplace.plugin]]\npath = '{path}'\n"
        );
        let error = parse(&input).unwrap_err();
        let headlines: Vec<_> = error.problems.iter().map(|p| p.headline.as_str()).collect();
        assert_eq!(
            headlines,
            [
                "invalid marketplace name",
                "empty marketplace owner",
                "invalid marketplace plugin path"
            ]
        );
        assert_eq!(error.problems[2].table, "marketplace.plugin[0]");
        assert!(!error.problems[2].help.is_empty());
    }
}

#[test]
fn reports_unknown_keys_in_marketplace_and_plugin_entries() {
    let error = parse(
        "[marketplace]\nname = 'catalog'\nowner = 'Example'\nownr = 'x'\n\
        [[marketplace.plugin]]\npath = 'plugins/x'\nunknown = 'https://example.org/x'\n",
    )
    .unwrap_err();
    assert_eq!(error.problems[0].table, "marketplace");
    assert_eq!(error.problems[0].help, "did you mean `owner`?");
    assert_eq!(error.problems[1].table, "marketplace.plugin[0]");
    assert!(error.problems[1].cause.contains("`unknown`"));
}

#[test]
fn rejects_queries_and_fragments_in_marketplace_git_urls() {
    for suffix in ["?token=private-token", "#private-fragment"] {
        let text = format!(
            "[marketplace]\nname = 'catalog'\nowner = 'Example'\n[[marketplace.plugin]]\n\
             name = 'tools'\ngit = 'https://example.org/tools.git{suffix}'\nunpinned = true\n"
        );
        let error = parse(&text).unwrap_err();
        assert_eq!(error.problems[0].table, "marketplace.plugin[0]");
        assert!(
            error.problems[0]
                .help
                .contains("remove the query or fragment")
        );
        assert!(!error.to_string().contains("private-"));
    }
}

#[test]
fn validates_remote_marketplace_entries() {
    let prefix = "[marketplace]\nname = 'catalog'\nowner = 'Example'\n[[marketplace.plugin]]\n";
    let git = "git = 'https://example.org/tools.git'\n";
    let remote = format!("{git}name = 'tools'\n");
    let rev = format!("rev = '{}'\n", "ab".repeat(20));
    for entry in [
        format!("{remote}{rev}"),
        format!("{remote}tag = 'release/v1'\n"),
        format!("{remote}{rev}tag = 'release/v1'\nsubdir = './plugins//tools/'\n"),
        format!("{remote}unpinned = true\n"),
        format!("name = 'tools'\ngit = 'ssh://git@example.org/tools.git'\n{rev}"),
    ] {
        parse(&format!("{prefix}{entry}")).unwrap();
    }

    let cases = [
        (format!("{remote}path = 'plugins/tools'"), "exactly one"),
        ("name = 'tools'".into(), "exactly one"),
        (format!("{git}{rev}"), "name"),
        (format!("{remote}branch = 'main'"), "pin with"),
        (format!("{remote}{rev}unexpected = true"), "unexpected"),
        (remote.clone(), "unpinned"),
        (format!("{remote}unpinned = false"), "unpinned"),
        (format!("{remote}{rev}unpinned = true"), "conflicting"),
        (
            format!("{remote}tag = 'v1'\nunpinned = true"),
            "conflicting",
        ),
        (format!("{git}name = 'Upper'\n{rev}"), "package name"),
        (format!("{remote}rev = '1234'"), "40 lowercase"),
        (
            format!("{remote}rev = '{}'", "AB".repeat(20)),
            "40 lowercase",
        ),
        (
            format!("{remote}rev = '{}'", "gg".repeat(20)),
            "40 lowercase",
        ),
        ("path = 'plugins/tools'\nname = 'tools'".into(), "remote"),
    ];
    for (entry, expected) in cases {
        let error = parse(&format!("{prefix}{entry}")).unwrap_err();
        assert!(
            error.problems.iter().any(|problem| {
                [&problem.headline, &problem.cause, &problem.help]
                    .iter()
                    .any(|field| field.contains(expected))
            }),
            "{entry}: {error}"
        );
    }

    for url in [
        "http://example.org/tools",
        "file:///tmp/tools",
        "/tmp/tools",
        "git@example.org:tools",
        "https::example.org/tools",
        "https://example.org",
        "https://user:secret token@example.org/tools",
    ] {
        let error = parse(&format!("{prefix}name = 'tools'\ngit = '{url}'\n{rev}")).unwrap_err();
        assert!(!error.to_string().contains("secret token"));
    }
    for url in [
        "https://user:secret@example.org/tools.git",
        "https://token-only@example.org/tools.git",
        "ssh://git:secret@example.org/tools.git",
    ] {
        let error = parse(&format!("{prefix}name = 'tools'\ngit = '{url}'\n{rev}")).unwrap_err();
        assert!(error.to_string().contains("credentials in the git URL"));
        assert!(!error.to_string().contains("secret"));
        assert!(!error.to_string().contains("token-only"));
    }
    parse(&format!(
        "{prefix}name = 'tools'\ngit = 'ssh://git@example.org/tools.git'\n{rev}"
    ))
    .unwrap();
    for subdir in [
        "",
        ".",
        "./",
        "../tools",
        "plugins/../tools",
        "/plugins/tools",
        r"plugins\tools",
        "C:tools",
        "./C:/tools",
    ] {
        assert!(
            parse(&format!("{prefix}{remote}{rev}subdir = '{subdir}'")).is_err(),
            "{subdir}"
        );
    }
    for tag in [
        "",
        "-v1",
        "a..b",
        "a@{b",
        "refs//v1",
        "/v1",
        "v1/",
        ".v1",
        "v1.lock",
        "v1/old.lock/new",
        "v1.",
        "v1^{}",
        "v 1",
        "v1*",
    ] {
        assert!(
            parse(&format!("{prefix}{remote}tag = '{tag}'")).is_err(),
            "{tag}"
        );
    }
    let error = parse(&format!(
        "{prefix}{remote}{rev}[[marketplace.plugin]]\n{remote}{rev}"
    ))
    .unwrap_err();
    assert_eq!(
        error.problems[0].headline,
        "duplicate marketplace plugin name"
    );
}
#[test]
fn adds_marketplace_without_reordering_comments_or_changing_line_endings() {
    use knacksack::manifest::{ManifestDoc, MarketplaceLocation};

    let text = "# workspace\r\n[marketplaces]\r\n# existing\r\nz = 'https://example.org/z' # keep\r\n\r\n[dependencies]\r\n# dependencies";
    let mut doc = ManifestDoc::parse(text).unwrap();
    doc.add_marketplace(
        "a",
        &MarketplaceLocation::Url("https://example.org/marketplace.json".into()),
    )
    .unwrap();
    let updated = doc.to_string();
    assert_eq!(
        updated,
        "# workspace\r\n[marketplaces]\r\n# existing\r\nz = 'https://example.org/z' # keep\r\na = { url = \"https://example.org/marketplace.json\" }\r\n\r\n[dependencies]\r\n# dependencies"
    );
    doc.add_marketplace(
        "z",
        &MarketplaceLocation::Git("https://example.org/other".into()),
    )
    .unwrap();
    assert_eq!(doc.to_string(), updated);
}

#[test]
fn adding_a_marketplace_keeps_interleaved_dotted_entries_in_order() {
    use knacksack::manifest::MarketplaceLocation;
    let original = "marketplaces.z = 'https://example.org/z'\nagents = ['claude'] # keep\nmarketplaces.y = 'https://example.org/y'\n[dependencies]\n";
    let mut doc = ManifestDoc::parse(original).unwrap();
    doc.add_marketplace(
        "a",
        &MarketplaceLocation::Git("https://example.org/a".into()),
    )
    .unwrap();
    assert_eq!(
        doc.to_string(),
        original.replace(
            "[dependencies]",
            "marketplaces.a = \"https://example.org/a\"\n[dependencies]"
        ),
    );
}
