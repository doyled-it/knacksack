use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::prelude::*;
use serde_json::{Value, json};

const STATUS: &str = "Resolved 14 packages in 38ms\n";
const DETAIL: &str = "looked at 2 sources";
const ERROR: &str = "error: no package named `superpowers` in any source\n";
const CAUSE_80: &str = concat!(
    "  cause: looked in 2 sources: the doyled-it marketplace and the registry and\n",
    "         found no package published with that name in either source\n",
);
const CAUSE_100: &str = concat!(
    "  cause: looked in 2 sources: the doyled-it marketplace and the registry and found no package\n",
    "         published with that name in either source\n",
);
const HELP: &str = "  help: run `ks search superpowers` to see close matches\n";
// `ks init -g` with a relative config folder fails the same way on every machine.
const CONFIG_DIAGNOSTIC: &str = concat!(
    "error: no global knacksack config directory found\n",
    "  cause: the config directory must have an absolute path\n",
    "  help: set KNACKSACK_CONFIG_DIR\n",
);

fn binaries() -> [Command; 2] {
    [cargo_bin_cmd!("ks"), cargo_bin_cmd!("knacksack")].map(|mut command| {
        command.env_clear();
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    })
}

#[test]
fn piped_demo_sends_plain_output_to_stderr_and_wraps_at_80_columns() {
    let expected = format!("{STATUS}{ERROR}{CAUSE_80}{HELP}");
    for mut binary in binaries() {
        binary
            .arg("__style-demo")
            .assert()
            .code(1)
            .stdout("")
            .stderr(expected.clone());
    }
}

#[test]
fn demo_honors_colour_precedence() {
    for (environment, args, colour) in [
        (
            &[("NO_COLOR", "1"), ("FORCE_COLOR", "1")][..],
            &[][..],
            false,
        ),
        (&[("NO_COLOR", "1")][..], &["--color", "always"][..], true),
        (&[("FORCE_COLOR", "1")][..], &[][..], true),
        (&[("CLICOLOR_FORCE", "1")][..], &[][..], true),
        (
            &[("FORCE_COLOR", "1")][..],
            &["--color", "never"][..],
            false,
        ),
    ] {
        for mut binary in binaries() {
            let assert = binary
                .arg("__style-demo")
                .envs(environment.iter().copied())
                .args(args)
                .assert()
                .code(1)
                .stdout("");
            let stderr = &assert.get_output().stderr;
            assert_eq!(stderr.contains(&0x1b), colour);
        }
    }
}

#[test]
fn demo_wraps_help_at_a_narrow_width() {
    for (width, help) in [
        (
            "40",
            "  help: run `ks search superpowers` to\n        see close matches\n",
        ),
        ("120", HELP),
    ] {
        for mut binary in binaries() {
            binary
                .arg("__style-demo")
                .env("COLUMNS", width)
                .assert()
                .code(1)
                .stderr(predicate::str::contains(help));
        }
    }
}

#[test]
fn demo_caps_diagnostic_wrapping_at_100_columns() {
    for mut binary in binaries() {
        binary
            .arg("__style-demo")
            .env("COLUMNS", "200")
            .assert()
            .code(1)
            .stdout("")
            .stderr(format!("{STATUS}{ERROR}{CAUSE_100}{HELP}"));
    }
}

#[test]
fn demo_json_sends_one_error_document_to_stdout_and_suppresses_status() {
    for mut binary in binaries() {
        let assert = binary
            .args(["__style-demo", "--json", "-v"])
            .assert()
            .code(1)
            .stderr(format!("{ERROR}{CAUSE_80}{HELP}"));
        assert_eq!(
            assert.get_output().stdout,
            concat!(
                r#"{"status":"error","error":{"headline":"no package named `superpowers` in any source","#,
                r#""cause":["looked in 2 sources: the doyled-it marketplace and the registry and found no package published with that name in either source"],"#,
                r#""help":["run `ks search superpowers` to see close matches"],"code":1}}"#,
                "\n"
            )
            .as_bytes()
        );
    }
}

#[test]
fn json_stdout_stays_plain_with_colour_forced() {
    for mut binary in binaries() {
        let assert = binary
            .env("KNACKSACK_CONFIG_DIR", "relative")
            .args(["init", "-g", "--json", "--color", "always"])
            .assert()
            .code(1);
        let output = assert.get_output();
        assert!(output.stderr.contains(&0x1b));
        assert!(!output.stdout.contains(&0x1b));
        assert_config_json(&output.stdout);
    }
}

#[test]
fn quiet_and_verbose_report_the_same_diagnostic() {
    for (args, json_mode) in [
        (&["-q", "--json"][..], true),
        (&["-v"][..], false),
        (&["--json", "-v"][..], true),
    ] {
        for mut binary in binaries() {
            let assert = binary
                .env("KNACKSACK_CONFIG_DIR", "relative")
                .args(["init", "-g"])
                .args(args)
                .assert()
                .code(1)
                .stderr(CONFIG_DIAGNOSTIC);
            let stdout = &assert.get_output().stdout;
            if json_mode {
                assert_config_json(stdout);
            } else {
                assert!(stdout.is_empty());
            }
        }
    }
}

fn assert_config_json(stdout: &[u8]) {
    assert_eq!(stdout.last(), Some(&b'\n'));
    assert_eq!(stdout.split(|&byte| byte == b'\n').count(), 2);
    assert_eq!(
        serde_json::from_slice::<Value>(stdout).unwrap(),
        json!({
            "status": "error",
            "error": {
                "headline": "no global knacksack config directory found",
                "cause": ["the config directory must have an absolute path"],
                "help": ["set KNACKSACK_CONFIG_DIR"],
                "code": 1
            }
        })
    );
}

#[test]
fn quiet_only_hides_the_demo_status() {
    for mut binary in binaries() {
        binary
            .args(["__style-demo", "-q"])
            .assert()
            .code(1)
            .stdout("")
            .stderr(format!("{ERROR}{CAUSE_80}{HELP}"));
    }
}

#[test]
fn verbose_adds_one_dim_detail_line() {
    for mut binary in binaries() {
        binary
            .args(["__style-demo", "-vv", "--color", "always"])
            .assert()
            .code(1)
            .stderr(predicate::str::contains(format!(
                "38ms\x1b[0m\n  \x1b[2m{DETAIL}\x1b[0m\n"
            )));
    }
}

#[test]
fn demo_is_hidden_from_help() {
    for mut binary in binaries() {
        binary
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("__style-demo").not());
    }
}
