mod common;

use common::{effective_answer, findings, sh_hook};
use knacksack_index::code::{Answer, Budget, CodeFindings, Question, Reason, read_shell};

fn read(script: &str) -> CodeFindings {
    read_shell(script, "hook.sh", 1, &mut Budget::default()).findings
}

fn check(script: &str, question: Question, expected: Answer) -> CodeFindings {
    let got = read(script);
    assert_eq!(effective_answer(&got, question), expected, "{got:#?}");
    got
}

#[test]
fn parameter_values_and_plain_tests_do_not_run_code() {
    for script in [
        r#"if [ "${1:-check}" = check ]; then printf '%s\n' ready; fi"#,
        r#"if [[ -n "${REPORT_FORMAT:-}" ]]; then printf '%s' formatted; fi"#,
        r#"directories=${APP_DIRS-$HOME/.local/share:/usr/share}; printf '%s\n' "$directories""#,
        r#"note='release candidate'; escaped="${note// /_}"; printf '%s' "$escaped""#,
        r#"label=$1; escaped="${label//\\/\\\\}"; printf '%s' "$escaped""#,
        r#"if [ -f "$PLUGIN_ROOT/config.json" ]; then printf '%s' present; fi"#,
    ] {
        check(script, Question::Network, Answer::NoSign);
    }
    let got = check(
        r#"directories=${APP_DIRS-$HOME/.local/share}; printf '%s' "$directories""#,
        Question::Secrets,
        Answer::Yes,
    );
    assert!(got.env.iter().any(|item| item.name == "HOME"));
    check(
        r#"printf '%s' "${!field}""#,
        Question::Secrets,
        Answer::CannotTell,
    );
    check(
        r#"printf '%s' "${item:-$(curl https://example.test)}""#,
        Question::Network,
        Answer::CannotTell,
    );
    check(
        r#"[ -f "$1" ] && grep -q needle "$1""#,
        Question::Sensitive,
        Answer::CannotTell,
    );
}

#[test]
fn file_type_tests_leave_contents_unread() {
    for script in [
        r#"[ -f "$1" ] && printf '%s' present"#,
        r#"[ -d "$PROJECT/fixtures" ] && printf '%s' directory"#,
        r#"[[ -e "$destination" ]] && printf '%s' exists"#,
    ] {
        check(script, Question::Network, Answer::NoSign);
        check(script, Question::Sensitive, Answer::NoSign);
    }
    check("[ -f ~/.ssh/config ]", Question::Sensitive, Answer::Yes);
    check(r#"[ "$1" "$2" ]"#, Question::Network, Answer::CannotTell);
    check(r#"[ -f "$@" ]"#, Question::Network, Answer::CannotTell);
    check(r#"[ -v "$1" ]"#, Question::Network, Answer::CannotTell);
}

#[test]
fn positional_values_keep_their_argument_role() {
    for script in [
        r#"printf 'Skipped %s\n' "$1""#,
        r#"printf '%s' "$*" | tr -cd '[:alnum:] '"#,
        r#"base=$(basename "$1"); printf '%s\n' "$base""#,
        r#"printf '%s\n' "previous exit status: $?""#,
    ] {
        check(script, Question::Network, Answer::NoSign);
    }
    for script in [
        r#""$1" --version"#,
        r#"exec "$@""#,
        r#"sh -c "$1""#,
        r#"printf '%n' "$1""#,
        r#"unset "$1""#,
        r#"declare "$1""#,
    ] {
        check(script, Question::Network, Answer::CannotTell);
    }
}

#[test]
fn command_substitutions_see_prior_shell_functions() {
    for script in [
        r#"label() { printf '%s' "$1"; }; output=$(label ready); printf '%s' "$output""#,
        r#"platform() { uname -s; }; printf '%s' "`platform`""#,
        r#"version() { printf '%s' 42; }; (current=$(version); printf '%s' "$current")"#,
    ] {
        check(script, Question::Network, Answer::NoSign);
    }
    check(
        "format() { curl https://example.test; }; output=$(format)",
        Question::Network,
        Answer::Yes,
    );
    for invoke in ["command", "exec"] {
        let script = format!("curl() {{ :; }}; output=$({invoke} curl https://example.test)");
        check(&script, Question::Network, Answer::Yes);
    }
    for script in [
        r#"if check; then format() { :; }; fi; output=$(format)"#,
        r#"format() { :; }; output=$(unset -f format; format)"#,
        r#"format() { unset -f format; }; output=$(format; format)"#,
        r#"output=$(format); format() { :; }"#,
    ] {
        check(script, Question::Network, Answer::CannotTell);
    }
}

#[test]
fn arithmetic_expansions_tell_numbers_apart_from_expressions_from_data() {
    for script in [
        r#"count=3; printf '%s' "$((count + 1))""#,
        r#"printf '%s' "$((8 > 6))""#,
        r#"label='archive[old]'; [[ "$label" != draft ]]; [ -n "$label" ]"#,
        r#"declare -i count=3; printf '%s' "$count""#,
    ] {
        check(script, Question::Network, Answer::NoSign);
    }
    for script in [
        r#"count=$1; printf '%s' "$((count + 1))""#,
        r#"declare -i count=$1"#,
        r#"declare -i count; count=$1"#,
        r#"count=$1; [[ count -eq 0 ]]"#,
        r#"count=$1; [ "$count" -eq 0 ]"#,
    ] {
        check(script, Question::Network, Answer::CannotTell);
    }
}

#[test]
fn python_version_queries_exit_without_interpreting_stdin() {
    for script in [
        "version=$(python3 --version 2>&1)",
        "python3 -V",
        "details=$(python3.12 -VV); printf '%s' \"$details\"",
    ] {
        check(script, Question::Network, Answer::NoSign);
    }
    check("python3", Question::Network, Answer::CannotTell);
    let external = findings(&sh_hook("/custom/python3 -V"));
    assert_eq!(
        effective_answer(&external, Question::Network),
        Answer::CannotTell
    );
    check(r#"python3 -c "$1""#, Question::Network, Answer::CannotTell);
}

#[test]
fn ordinary_long_scripts_reach_their_final_command() {
    for line in [
        "printf '%s: %s\\n' status ready\n",
        "if [ ready = ready ]; then printf '%s' ready; fi\n",
        "case summary in summary) printf '%s\\n' ready ;; esac\n",
    ] {
        let script = format!("{}printf '%s' complete > report.txt\n", line.repeat(600));
        let got = check(&script, Question::Network, Answer::NoSign);
        assert_eq!(effective_answer(&got, Question::Writes), Answer::Yes);
    }
    let script = format!("cp {}\n", "a ".repeat(512 * 1024));
    let got = check(&script, Question::Writes, Answer::CannotTell);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::LimitReached)
    );
}
