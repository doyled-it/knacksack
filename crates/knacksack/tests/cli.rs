use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::{contains, is_empty};

fn binaries() -> [Command; 2] {
    [cargo_bin_cmd!("ks"), cargo_bin_cmd!("knacksack")].map(|mut command| {
        command.env_clear();
        command
    })
}

#[test]
fn every_command_reaches_its_stub_in_both_binaries() {
    let commands: &[(&[&str], &str)] = &[
        (&["init"], "init"),
        (&["add", "example", "another"], "add"),
        (&["remove", "example", "another"], "remove"),
        (&["sync"], "sync"),
        (&["lock"], "lock"),
        (&["update"], "update"),
        (&["update", "example"], "update"),
        (&["outdated"], "outdated"),
        (&["tree"], "tree"),
        (&["why", "example"], "why"),
        (&["list"], "list"),
        (&["search", "example"], "search"),
        (&["info", "example"], "info"),
        (&["doctor"], "doctor"),
        (&["adopt"], "adopt"),
        (&["new", "--skill"], "new"),
        (&["new", "--plugin", "example"], "new"),
        (&["new", "--marketplace", "example"], "new"),
        (&["check"], "check"),
        (&["version", "major"], "version"),
        (&["version", "minor"], "version"),
        (&["version", "patch"], "version"),
        (&["release"], "release"),
        (&["publish"], "publish"),
        (&["marketplace", "build"], "marketplace build"),
        (&["self", "update"], "self update"),
        (&["cache", "clean"], "cache clean"),
        (&["completions", "bash"], "completions"),
    ];

    for (args, path) in commands {
        for mut binary in binaries() {
            binary
                .args(*args)
                .assert()
                .code(3)
                .stdout(is_empty())
                .stderr(contains(format!(
                    "error: `ks {path}` is not implemented yet"
                )));
        }
    }
}

#[test]
fn help_and_version_are_available_at_each_command_level() {
    for path in [&[][..], &["add"], &["marketplace", "build"]] {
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
    ] {
        cargo_bin_cmd!("ks").env_clear().args(args).assert().code(2);
    }
}

#[test]
fn global_options_work_after_subcommands() {
    for args in [
        &["sync", "--locked", "--json", "-g"][..],
        &["sync", "--global", "--quiet", "--color", "auto"],
        &["marketplace", "build", "-q", "--color", "never"],
        &["marketplace", "build", "-vv", "--color", "always"],
        &["sync", "--verbose"],
    ] {
        cargo_bin_cmd!("ks").env_clear().args(args).assert().code(3);
    }
}

#[test]
fn new_requires_exactly_one_kind() {
    for args in [&["new"][..], &["new", "--skill", "--plugin"]] {
        cargo_bin_cmd!("ks").env_clear().args(args).assert().code(2);
    }
}

#[test]
fn version_rejects_unknown_bump_kinds() {
    cargo_bin_cmd!("ks")
        .env_clear()
        .args(["version", "bogus"])
        .assert()
        .code(2);
}
