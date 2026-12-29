use std::collections::BTreeSet;

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::{contains, is_empty};

fn binaries() -> [Command; 2] {
    [cargo_bin_cmd!("ks"), cargo_bin_cmd!("knacksack")].map(isolated)
}

fn isolated(mut command: Command) -> Command {
    command.env_clear();
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

#[test]
fn top_level_help_groups_commands_and_shows_examples() {
    for mut binary in binaries() {
        binary
            .arg("--help")
            .assert()
            .success()
            .stdout(contains("\nInstall:\n"))
            .stdout(contains("\nAuthor:\n"))
            .stdout(contains("\nHousekeeping:\n"))
            .stdout(contains("ks add superpowers"))
            .stdout(contains("ks sync --locked"))
            .stdout(contains("https://github.com/doyled-it/knacksack"));
    }
}

#[test]
fn grouped_help_aligns_descriptions_at_all_supported_widths() {
    for width in 20..=100 {
        let output = isolated(cargo_bin_cmd!("ks"))
            .env("COLUMNS", width.to_string())
            .arg("--help")
            .assert()
            .success();
        let help = String::from_utf8_lossy(&output.get_output().stdout);
        let groups = help.split_once("Install:\n").unwrap().1;
        let groups = groups.split_once("\nOptions:").unwrap().0;
        let columns: BTreeSet<_> = ["init", "new", "completions", "help"]
            .into_iter()
            .map(|name| {
                let mut lines = groups.lines();
                let row = lines
                    .find_map(|line| {
                        let tail = line.strip_prefix("  ")?.strip_prefix(name)?;
                        (tail.is_empty() || tail.starts_with(' ')).then_some(tail)
                    })
                    .unwrap();
                if row.trim().is_empty() {
                    let next = lines.next().unwrap();
                    next.len() - next.trim_start().len()
                } else {
                    2 + name.len() + row.len() - row.trim_start().len()
                }
            })
            .collect();
        assert_eq!(columns.len(), 1, "width {width}: {columns:?}\n{help}");
    }
}

#[test]
fn add_help_lists_exclusion_selectors() {
    let output = isolated(cargo_bin_cmd!("ks"))
        .args(["add", "--help"])
        .assert()
        .success();
    let help = String::from_utf8_lossy(&output.get_output().stdout);
    let without = help.split_once("--without <PART>").unwrap().1;
    let section = without.split_once("--agent").unwrap().0;
    for selector in [
        "hooks",
        "hook:<event>",
        "snake_case",
        "mcp:<name>",
        "lsp:<name>",
        "monitor:<name>",
        "module:<path>",
        "setting:<name>",
        "skills/<name>",
        "commands/<name>",
        "agents/<name>",
    ] {
        assert!(section.contains(selector), "{section}");
    }
}

#[test]
fn add_help_describes_shared_marketplace_and_package_options() {
    isolated(cargo_bin_cmd!("ks"))
        .args(["add", "--help"])
        .assert()
        .success()
        .stdout(contains("Package names with optional semver requirements"))
        .stdout(contains("Several packages can share one marketplace"))
        .stdout(contains("Exclude a part from every package"))
        .stdout(contains("Record the target agents for every package"));
}

#[test]
fn publisher_claim_note_has_one_source() {
    use knacksack::output::powers::PUBLISHER_CLAIM_NOTE;
    use std::{fs, path::Path};

    fn find_duplicates(dir: &Path, duplicates: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                find_duplicates(&path, duplicates);
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let lines: Vec<_> = source.lines().map(str::trim).collect();
            let allowed = if path.ends_with("output/powers.rs") {
                lines
                    .iter()
                    .position(|line| line.starts_with("pub const PUBLISHER_CLAIM_NOTE: &str ="))
                    .map(|definition| {
                        let first = lines[..definition]
                            .iter()
                            .rposition(|line| !line.starts_with("///"))
                            .map_or(0, |line| line + 1);
                        let last = definition + usize::from(lines[definition].ends_with('='));
                        first..=last
                    })
            } else {
                None
            };
            for (number, line) in lines.into_iter().enumerate() {
                if line.contains(PUBLISHER_CLAIM_NOTE)
                    && !allowed
                        .as_ref()
                        .is_some_and(|range| range.contains(&number))
                {
                    duplicates.push(format!("{}:{}", path.display(), number + 1));
                }
            }
        }
    }

    let mut duplicates = Vec::new();
    find_duplicates(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut duplicates,
    );
    assert!(
        duplicates.is_empty(),
        "use PUBLISHER_CLAIM_NOTE in {duplicates:?}"
    );
}

#[test]
fn every_visible_command_has_a_test_row() {
    let actual: BTreeSet<_> = knacksack::command_paths().into_iter().collect();
    let expected: BTreeSet<_> = [
        "init",
        "cache clean",
        "completions",
        "lock",
        "sync",
        "add",
        "adopt",
        "remove",
        "update",
        "outdated",
        "tree",
        "why",
        "list",
        "doctor",
        "marketplace build",
        "new",
        "check",
        "version",
        "release",
        "publish",
        "yank",
        "unyank",
        "search",
        "info",
        "self update",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(actual, expected, "every visible leaf needs a test row");
}

#[test]
fn registry_read_commands_report_the_unconfigured_registry() {
    let config = tempfile::tempdir().unwrap();
    for args in [["search", "example"], ["info", "example"]] {
        for mut binary in binaries() {
            binary
                .env("KNACKSACK_CONFIG_DIR", config.path())
                .env("KNACKSACK_STATE_DIR", config.path().join("state"))
                .env("KNACKSACK_REGISTRY_ROOT_KEYS", "")
                .args(args)
                .assert()
                .code(1)
                .stdout(is_empty())
                .stderr(contains("no registry is configured"));
        }
    }
}

#[test]
fn self_update_help_describes_check_in_both_binaries() {
    for mut binary in binaries() {
        binary
            .args(["self", "update", "--help"])
            .assert()
            .success()
            .stdout(contains("--check"));
    }
}

#[test]
fn help_and_version_are_available_at_each_command_level() {
    for path in [
        &[][..],
        &["add"],
        &["lock"],
        &["marketplace", "build"],
        &["yank"],
        &["unyank"],
    ] {
        for mut binary in binaries() {
            binary
                .args(path)
                .arg("--help")
                .assert()
                .success()
                .stdout(contains("Usage:"));
        }
        for mut binary in binaries() {
            binary
                .args(path)
                .arg("-V")
                .assert()
                .success()
                .stdout(contains(env!("CARGO_PKG_VERSION")));
        }
    }
}

#[test]
fn quiet_conflicts_with_verbose_even_across_command_levels() {
    for args in [
        &["-q", "-v", "sync"][..],
        &["sync", "-q", "-v"],
        &["-q", "sync", "-v"],
        &["-v", "marketplace", "build", "-q"],
        &["-vv", "-q", "sync"],
    ] {
        isolated(cargo_bin_cmd!("ks"))
            .args(args)
            .assert()
            .code(2)
            .stdout(is_empty())
            .stderr(contains(
                "error: the argument '--quiet' cannot be used with '--verbose'\n\nUsage: ks",
            ));
    }
}

#[test]
fn usage_errors_keep_stdout_empty_in_json_mode() {
    for mut binary in binaries() {
        binary
            .args(["--json", "add"])
            .assert()
            .code(2)
            .stdout(is_empty())
            .stderr(contains(
                "the following required arguments were not provided",
            ))
            .stderr(contains("Usage:"));
    }
}

#[test]
fn global_options_work_after_subcommands() {
    let config = tempfile::tempdir().unwrap();
    for args in [
        &["cache", "clean", "-q", "--color", "never"][..],
        &["cache", "clean", "-vv", "--color", "always"],
    ] {
        isolated(cargo_bin_cmd!("ks"))
            .env("HOME", config.path().join("home"))
            .env("USERPROFILE", config.path().join("home"))
            .env("KNACKSACK_CACHE_DIR", config.path().join("cache"))
            .env("KNACKSACK_STATE_DIR", config.path().join("state"))
            .env("KNACKSACK_CONFIG_DIR", config.path().join("config"))
            .args(args)
            .assert()
            .code(0);
    }
    isolated(cargo_bin_cmd!("ks"))
        .env("KNACKSACK_CONFIG_DIR", config.path())
        .args(["list", "--global", "--json", "--color", "auto"])
        .assert()
        .success()
        .stdout(contains("\"packages\":[]"));
}

#[test]
fn new_requires_exactly_one_kind() {
    isolated(cargo_bin_cmd!("ks"))
        .args(["new", "--help"])
        .assert()
        .success()
        .stdout(contains("<--skill|--plugin|--marketplace> [NAME]"));
    for args in [&["new"][..], &["new", "--skill", "--plugin"]] {
        isolated(cargo_bin_cmd!("ks")).args(args).assert().code(2);
    }
}

#[test]
fn version_rejects_unknown_bump_kinds() {
    isolated(cargo_bin_cmd!("ks"))
        .args(["version", "bogus"])
        .assert()
        .code(2);
}

#[test]
fn clap_output_honors_colour_on_both_streams() {
    type Case<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str], bool);
    let cases: &[Case<'_>] = &[
        (&[], &[], false),
        (&[("FORCE_COLOR", "1")], &[], true),
        (&[("FORCE_COLOR", "1"), ("NO_COLOR", "1")], &[], false),
        (&[("FORCE_COLOR", "1")], &["--color", "never"], false),
        (&[("NO_COLOR", "1")], &["--color=always"], true),
        (&[], &["--color", "always"], true),
    ];

    for &(environment, args, colour) in cases {
        for (tail, exit_code) in [(&["--help"][..], 0), (&["--unknown"][..], 2)] {
            for path in [&[][..], &["sync"][..]] {
                let assert = isolated(cargo_bin_cmd!("ks"))
                    .envs(environment.iter().copied())
                    .args(path)
                    .args(args)
                    .args(tail)
                    .assert()
                    .code(exit_code);
                let output = assert.get_output();
                let (message, other_stream) = if exit_code == 0 {
                    (&output.stdout, &output.stderr)
                } else {
                    (&output.stderr, &output.stdout)
                };
                assert!(!message.is_empty());
                assert!(other_stream.is_empty());
                assert_eq!(
                    message.contains(&0x1b),
                    colour,
                    "{environment:?} {path:?} {args:?} {tail:?}"
                );
            }
        }
    }
}

#[test]
fn clap_colour_ignores_arguments_after_the_option_terminator() {
    let assert = isolated(cargo_bin_cmd!("ks"))
        .args(["sync", "--", "--color=always"])
        .assert()
        .code(2);
    assert!(!assert.get_output().stderr.contains(&0x1b));
}

#[test]
fn clap_help_uses_columns_for_wrapping() {
    let help = |columns: &str| {
        let output = isolated(cargo_bin_cmd!("ks"))
            .env("COLUMNS", columns)
            .args(["marketplace", "build", "--help"])
            .assert()
            .success();
        String::from_utf8(output.get_output().stdout.clone()).unwrap()
    };
    // The usage line carries the binary name, which is `ks.exe` on Windows.
    let narrow = help("45");
    assert!(narrow.lines().all(|line| line.len() <= 45), "{narrow}");
    assert!(narrow.lines().count() > help("100").lines().count());
    assert_eq!(help("100"), help("200"));
}

#[test]
fn clap_uses_documented_exit_codes_for_short_help_and_invalid_colour() {
    for mut binary in binaries() {
        binary
            .args(["-h"])
            .assert()
            .code(0)
            .stdout(contains("Usage:"));
    }
    for mut binary in binaries() {
        binary
            .args(["--color", "bogus"])
            .assert()
            .code(2)
            .stderr(contains("bogus"));
    }
}

#[test]
fn clap_cross_level_conflict_uses_explicit_colour() {
    isolated(cargo_bin_cmd!("ks"))
        .args(["--color=always", "-q", "sync", "-v"])
        .assert()
        .code(2)
        .stderr(contains("\x1b["));
}

#[cfg(unix)]
#[test]
fn output_to_a_closed_pipe_preserves_the_command_exit_status() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::process::{Command, Stdio};

    let cases: &[(&[&str], i32)] = &[
        (&["--color=always", "--help"], 0),
        (&["--color=always", "--unknown"], 2),
        (&["--color=always", "__style-demo", "--json"], 1),
    ];
    for &(args, code) in cases {
        let (writer, reader) = UnixStream::pair().unwrap();
        drop(reader);
        let writer = OwnedFd::from(writer);
        let status = Command::new(env!("CARGO_BIN_EXE_ks"))
            .env_clear()
            .args(args)
            .stdout(Stdio::from(writer.try_clone().unwrap()))
            .stderr(Stdio::from(writer))
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(code), "{args:?}");
    }
}

#[test]
fn rehearsal_add_source_conflict_shows_a_single_package_example() {
    let dir = tempfile::tempdir().unwrap();
    for (args, example) in [
        (&["add", "a", "b", "--rev", "abc"][..], "ks add a --rev abc"),
        (
            &["-g", "add", "a", "b", "--marketplace", "m", "--rev", "abc"][..],
            "ks -g add a --marketplace m --rev abc",
        ),
        (
            &[
                "add",
                "a",
                "b",
                "--marketplace",
                "m",
                "--subdir",
                "plugins/a",
            ][..],
            "ks add a --subdir plugins/a --marketplace m",
        ),
        (
            &["add", "a", "b", "--marketplace", "m", "--tag", "v1.0.0"][..],
            "ks add a --marketplace m --tag v1.0.0",
        ),
        (
            &[
                "add",
                "a",
                "b",
                "--git",
                "https://example.org/repo",
                "--subdir",
                "tools/a",
                "--branch",
                "main",
                "--without",
                "hooks",
                "--without",
                "commands",
            ][..],
            "ks add a --git https://example.org/repo --subdir tools/a --branch main --without hooks --without commands",
        ),
        (
            &["add", "a", "b", "--path", "./plugins/a"][..],
            "ks add a --path ./plugins/a",
        ),
        (
            &[
                "add",
                "a",
                "b",
                "--git",
                "https://example.org/repo",
                "--tag",
                "v1.0.0",
            ][..],
            "ks add a --git https://example.org/repo --tag v1.0.0",
        ),
        (
            &["add", "a", "b", "--registry", "owner/a"][..],
            "ks add a --registry owner/a",
        ),
    ] {
        for (color, error, usage, help, bold, reset) in [
            ("never", "error:", "Usage:", "help", "", ""),
            (
                "always",
                "\x1b[1m\x1b[31merror:",
                "\x1b[1m\x1b[36mUsage:",
                "\x1b[1m\x1b[36mhelp",
                "\x1b[1m",
                "\x1b[0m",
            ),
        ] {
            let result = isolated(cargo_bin_cmd!("ks"))
                .current_dir(dir.path())
                .env("HOME", dir.path())
                .env("USERPROFILE", dir.path())
                .env("KNACKSACK_CONFIG_DIR", dir.path().join("config"))
                .env("KNACKSACK_CACHE_DIR", dir.path().join("cache"))
                .env("KNACKSACK_STATE_DIR", dir.path().join("state"))
                .args(["--color", color])
                .args(args)
                .assert()
                .code(2)
                .stdout(is_empty());
            let stderr = std::str::from_utf8(&result.get_output().stderr).unwrap();
            let mut lines = stderr.lines();
            let diagnostic =
                format!("{error}{reset} source and pin options require exactly one package");
            assert_eq!(lines.next(), Some(diagnostic.as_str()));
            let help_line =
                format!("  {help}{reset}: run one command per package, for example `{example}`");
            assert_eq!(lines.next(), Some(help_line.as_str()));
            assert_eq!(lines.next(), Some(""));
            let usage_line = lines.next().unwrap();
            assert!(
                usage_line.starts_with(&format!("{usage}{reset} {bold}")),
                "{stderr}"
            );
            assert!(
                usage_line.ends_with(&format!("{reset} [OPTIONS] <COMMAND>")),
                "{stderr}"
            );
            let more_help = format!("For more information, try '{bold}--help{reset}'.");
            assert_eq!(lines.collect::<Vec<_>>(), ["", more_help.as_str()]);
        }
    }
}

#[test]
fn no_sandbox_is_rejected_outside_install_commands() {
    for command in [
        vec!["info", "example", "--no-sandbox"],
        vec![
            "exec",
            "--powers",
            "invalid",
            "--part",
            "test",
            "--no-sandbox",
            "--",
            "/bin/true",
        ],
    ] {
        cargo_bin_cmd!("ks")
            .args(command)
            .assert()
            .code(2)
            .stderr(predicates::str::contains("--no-sandbox is only available"));
    }
}
