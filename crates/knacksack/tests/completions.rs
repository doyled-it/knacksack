use std::path::Path;
#[cfg(unix)]
use std::process::Command as Process;

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::{contains, is_empty};
use tempfile::tempdir;

const SHELLS: [&str; 5] = ["bash", "elvish", "fish", "powershell", "zsh"];

fn ks(binary: &str, home: &Path) -> Command {
    let mut command = match binary {
        "ks" => cargo_bin_cmd!("ks"),
        _ => cargo_bin_cmd!("knacksack"),
    };
    command
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .current_dir(home);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

fn script(binary: &str, shell: &str) -> String {
    let home = tempdir().unwrap();
    let output = ks(binary, home.path())
        .args(["completions", shell])
        .assert()
        .success()
        .stderr(is_empty())
        .get_output()
        .stdout
        .clone();
    String::from_utf8(output).unwrap()
}

#[test]
fn prints_a_script_for_every_shell_and_both_binaries_print_the_same() {
    for shell in SHELLS {
        let from_ks = script("ks", shell);
        assert!(from_ks.len() > 500, "{shell}: {from_ks}");
        assert_eq!(from_ks, script("knacksack", shell), "{shell}");
    }
}

#[test]
fn every_script_covers_both_command_names_and_the_real_subcommands() {
    for shell in SHELLS {
        let text = script("ks", shell);
        for expected in ["ks", "knacksack", "init", "cache", "completions", "doctor"] {
            assert!(text.contains(expected), "{shell} lacks {expected}");
        }
        assert!(
            !text.contains("__style-demo"),
            "{shell} lists a hidden command"
        );
    }
    assert!(script("ks", "zsh").starts_with("#compdef ks knacksack\n"));
    assert!(script("ks", "fish").contains("complete -c knacksack"));
    assert!(script("ks", "fish").contains("complete -c ks"));
    assert!(script("ks", "powershell").contains("-CommandName 'knacksack'"));
    assert!(script("ks", "powershell").contains("-CommandName 'ks'"));
    assert!(script("ks", "elvish").contains("arg-completer[knacksack]"));
    assert!(script("ks", "elvish").contains("arg-completer[ks]"));
    let bash = script("ks", "bash");
    assert!(bash.contains("_ks()") && bash.contains("_knacksack()"));
}

#[test]
fn json_and_quiet_do_not_change_the_script() {
    let home = tempdir().unwrap();
    let plain = script("ks", "bash");
    for flag in ["--json", "-q", "-v"] {
        let output = ks("ks", home.path())
            .args(["completions", "bash", flag])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        assert_eq!(String::from_utf8(output).unwrap(), plain, "{flag}");
    }
}

#[test]
fn a_missing_or_unknown_shell_is_a_usage_error() {
    let home = tempdir().unwrap();
    ks("ks", home.path())
        .arg("completions")
        .assert()
        .code(2)
        .stdout(is_empty())
        .stderr(contains("<SHELL>"));
    ks("ks", home.path())
        .args(["completions", "tcsh"])
        .assert()
        .code(2)
        .stdout(is_empty())
        .stderr(contains("invalid value 'tcsh'"))
        .stderr(contains(
            "[possible values: bash, elvish, fish, powershell, zsh]",
        ));
}

#[cfg(unix)]
fn have(shell: &str) -> bool {
    Process::new(shell)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(unix)]
fn run_in(shell: &str, args: &[&str], home: &Path, script_text: &str) -> std::process::Output {
    let mut command = Process::new(shell);
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("ZDOTDIR", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    let script_path = home.join("completions.script");
    std::fs::write(&script_path, script_text).unwrap();
    command.env("KS_COMPLETIONS", &script_path);
    command.output().unwrap()
}

#[cfg(unix)]
#[test]
fn bash_accepts_the_script_and_registers_both_names() {
    if !have("bash") {
        eprintln!("bash is not installed; skipping");
        return;
    }
    let home = tempdir().unwrap();
    let text = script("ks", "bash");
    let output = run_in(
        "bash",
        &[
            "-c",
            "source \"$KS_COMPLETIONS\" && complete -p ks knacksack",
        ],
        home.path(),
        &text,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("_ks ks") && stdout.contains("_knacksack knacksack"),
        "{stdout}"
    );
}

#[cfg(unix)]
#[test]
fn zsh_accepts_the_script_and_registers_both_names() {
    if !have("zsh") {
        eprintln!("zsh is not installed; skipping");
        return;
    }
    let home = tempdir().unwrap();
    let text = script("ks", "zsh");
    let output = run_in(
        "zsh",
        &[
            "-f",
            "-c",
            "autoload -Uz compinit && compinit -u -d \"$HOME/.zcompdump\" && eval \"$(cat $KS_COMPLETIONS)\" && print -r -- \"$_comps[ks] $_comps[knacksack]\"",
        ],
        home.path(),
        &text,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stdout.trim(), "_ks _knacksack", "{stdout}");
}

#[cfg(unix)]
#[test]
fn fish_accepts_the_script_and_registers_both_names() {
    if !have("fish") {
        eprintln!("fish is not installed; skipping");
        return;
    }
    let home = tempdir().unwrap();
    let text = script("ks", "fish");
    let output = run_in(
        "fish",
        &[
            "--no-config",
            "-c",
            "source $KS_COMPLETIONS; complete -c ks | head -1; complete -c knacksack | head -1",
        ],
        home.path(),
        &text,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("complete -c ks") && stdout.contains("complete -c knacksack"),
        "{stdout}"
    );
}
