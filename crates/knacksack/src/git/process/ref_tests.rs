use super::*;
use crate::{
    git::{CacheRepo, RefSpec},
    source::SourceId,
};

fn fake_git(root: &Path, script: &str) -> Git {
    let executable = root.join("git");
    crate::exec_support::write_executable(&executable, script);
    Git::default()
        .with_env(GitEnv::isolated(root, root.join("gitconfig")))
        .with_executable(executable)
}

#[test]
fn failed_ref_advertisement_keeps_the_narrow_diagnostic_and_can_retry() {
    let temp = tempfile::tempdir().unwrap();
    let git = fake_git(
        temp.path(),
        r#"#!/bin/sh
case " $* " in
  *" --version "*) printf 'git version 2.40.0\n' ;;
  *" ls-remote "*)
    if [ -f "$HOME/ready" ]; then
      printf '1111111111111111111111111111111111111111\tHEAD\n'
    else
      printf 'temporary failure at https://user:secret@example.org/fixture\n' >&2
      exit 9
    fi ;;
esac
"#,
    );
    let source = SourceId::parse_git("https://example.org/fixture", None).unwrap();
    let url = FetchUrl::parse("https://user:secret@example.org/fixture").unwrap();
    let narrow = CacheRepo::new(temp.path(), &source, git.clone());
    let memoized = CacheRepo::new(temp.path(), &source, git.memoize_remote_refs());
    let failure = |repo: &CacheRepo| {
        let error = repo.head_of(&url, RefSpec::DefaultBranch).unwrap_err();
        let diagnostic = Diagnostic::from(error);
        assert!(
            diagnostic
                .causes
                .iter()
                .all(|cause| !cause.contains("secret"))
        );
        (diagnostic.headline, diagnostic.causes, diagnostic.help)
    };
    assert_eq!(failure(&narrow), failure(&memoized));
    std::fs::write(temp.path().join("ready"), "").unwrap();
    assert_eq!(
        memoized
            .head_of(&url, RefSpec::DefaultBranch)
            .unwrap()
            .as_str(),
        "1111111111111111111111111111111111111111"
    );
}

#[test]
fn oversized_advertisement_falls_back_without_repeating_the_wide_probe() {
    let temp = tempfile::tempdir().unwrap();
    let git = fake_git(
        temp.path(),
        r#"#!/bin/sh
case " $* " in
  *" --version "*) printf 'git version 2.40.0\n' ;;
  *" refs/heads/* "*)
    printf 'wide\n' >> "$HOME/probes"
    head -c 33554433 /dev/zero ;;
  *" ls-remote "*)
    printf 'narrow\n' >> "$HOME/probes"
    printf '1111111111111111111111111111111111111111\tHEAD\n' ;;
esac
"#,
    );
    let source = SourceId::parse_git("https://example.org/fixture", None).unwrap();
    let url = FetchUrl::parse("https://example.org/fixture").unwrap();
    let repo = CacheRepo::new(temp.path(), &source, git.memoize_remote_refs());
    for _ in 0..2 {
        repo.head_of(&url, RefSpec::DefaultBranch).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(temp.path().join("probes")).unwrap(),
        "wide\nnarrow\nnarrow\n"
    );
}

#[test]
fn remote_probe_workers_stay_at_or_below_four() {
    let temp = tempfile::tempdir().unwrap();
    let git = fake_git(
        temp.path(),
        r#"#!/bin/sh
case " $* " in
  *" --version "*) printf 'git version 2.40.0\n' ;;
  *" ls-remote "*)
    printf 'start\n' >> "$HOME/workers"
    sleep 0.2
    printf 'end\n' >> "$HOME/workers" ;;
esac
"#,
    )
    .memoize_remote_refs();
    git.warm_remote_refs(
        (0..12).map(|id| FetchUrl::parse(&format!("https://example.org/repo-{id}")).unwrap()),
    );
    let events = std::fs::read_to_string(temp.path().join("workers")).unwrap();
    let (mut active, mut peak, mut starts) = (0, 0, 0);
    for event in events.lines() {
        match event {
            "start" => {
                active += 1;
                peak = peak.max(active);
                starts += 1;
            }
            "end" => active -= 1,
            _ => panic!("unexpected event {event}"),
        }
    }
    assert_eq!(starts, 12);
    assert_eq!(active, 0);
    assert!(peak <= 4, "peak {peak}: {events}");
}
