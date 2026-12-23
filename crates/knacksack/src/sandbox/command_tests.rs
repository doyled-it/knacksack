#[cfg(unix)]
use std::path::{Path, PathBuf};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};

#[cfg(unix)]
use super::command::shebang_chain;
use super::command::{decode_command, first_program, tokenize};

#[test]
fn command_encoding_preserves_shell_text_exactly_and_rejects_nul() {
    for original in [
        "",
        r#"printf '%s' "$value" 'a"\b' \"x\""#,
        "printf 'line one\nline two café 漢字' && printf done",
        &"a".repeat(96_000),
    ] {
        for encoded in [STANDARD.encode(original), URL_SAFE_NO_PAD.encode(original)] {
            assert_eq!(decode_command(&encoded).unwrap(), original);
        }
    }
    for invalid in [
        "!",
        &STANDARD.encode(b"hello\0world"),
        &STANDARD.encode([0xff]),
    ] {
        assert!(decode_command(invalid).is_err());
    }
}

#[test]
fn tokenizer_splits_words_and_preserves_their_quoted_contents() {
    let lookup = |name: &str| match name {
        "ROOT" => Some("/a b".to_owned()),
        "WORDS" => Some("two words".to_owned()),
        _ => None,
    };
    assert_eq!(
        tokenize(
            r#""$ROOT"/run 'a "$ROOT"' "" $WORDS x\ y "\q" "\$ROOT" "$MISSING""#,
            &lookup
        )
        .unwrap(),
        [
            "/a b/run",
            r#"a "$ROOT""#,
            "",
            "two",
            "words",
            "x y",
            r#"\q"#,
            "$ROOT",
            ""
        ]
    );
    let braced = ["\"", "$", "{ROOT}/run\"", " 'a|b' x\\;y"].concat();
    assert_eq!(
        tokenize(&braced, &lookup).unwrap(),
        ["/a b/run", "a|b", "x;y"]
    );
    assert_eq!(first_program(&braced, &lookup).as_deref(), Some("/a b/run"));
    assert_eq!(
        tokenize("printf a\\\nb café", &lookup).unwrap(),
        ["printf", "ab", "café"]
    );
    assert_eq!(
        tokenize(&"a".repeat(96_000), &lookup).unwrap()[0].len(),
        96_000
    );
}

#[test]
fn tokenizer_does_not_infer_programs_from_shell_syntax() {
    for script in [
        "x;y",
        "x&&y",
        "x|y",
        "x<y",
        "x>y",
        "(x)",
        "x & y",
        "x \u{60}y\u{60}",
        r#"x "$(y)""#,
        "x\ny",
        "x \0 y",
        "'unclosed",
        "x\\",
        "x *",
        "x # comment",
        "x $?",
        "x foo && bar",
    ] {
        assert!(tokenize(script, &|_| None).is_none(), "{script:?}");
        assert!(first_program(script, &|_| None).is_none(), "{script:?}");
    }
    assert_eq!(
        tokenize("printf '$(' '|' '\\' \\>", &|_| None).unwrap(),
        ["printf", "$(", "|", "\\", ">"]
    );
}

#[test]
fn first_program_skips_literal_leading_assignments() {
    let lookup = |name: &str| (name == "VALUE").then(|| "two words".into());
    for input in ["NAME=value OTHER='two words' ./run", "NAME=$VALUE ./run"] {
        assert_eq!(first_program(input, &lookup).as_deref(), Some("./run"));
    }
    assert_eq!(
        first_program("'NAME=value' ./run", &lookup).as_deref(),
        Some("NAME=value")
    );
    assert_eq!(
        first_program(r"NAME\=value ./run", &lookup).as_deref(),
        Some("NAME=value")
    );
    assert_eq!(first_program("NAME=value", &lookup), None);
    assert_eq!(first_program("PATH=./bin run", &lookup), None);
}

#[test]
#[cfg(unix)]
fn shebang_follows_env_and_its_resolved_interpreter() {
    let read = |path: &Path| {
        Ok(match path.to_str().unwrap() {
            "/plugin/start" => b"#!/usr/bin/env node".to_vec(),
            "/tool/bin/node" => b"#!/bin/sh -e".to_vec(),
            _ => vec![0xff],
        })
    };
    let which = |name: &str| (name == "node").then(|| PathBuf::from("/tool/bin/node"));
    assert_eq!(
        shebang_chain(Path::new("/plugin/start"), &read, &which).unwrap(),
        ["/usr/bin/env", "/tool/bin/node", "/bin/sh"].map(PathBuf::from)
    );
    assert!(shebang_chain(Path::new("/plugin/start"), &read, &|_| None).is_err());
    assert!(
        shebang_chain(
            Path::new("/plugin/start"),
            &|_| Ok(b"#!/usr/bin/env -S node --flag".to_vec()),
            &which,
        )
        .is_err()
    );
    assert!(
        shebang_chain(
            Path::new("/plugin/start"),
            &|_| Ok(b"#!/plugin/start".to_vec()),
            &which
        )
        .is_err()
    );
}
