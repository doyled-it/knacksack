use knacksack_index::code::{Budget, read_python};

#[test]
fn filesystem_metadata_checks_leave_sensitive_read_findings_to_content_and_listings() {
    for expression in [
        "os.path.exists('~/.claude/check')",
        "os.path.isfile('~/.claude/check')",
        "os.stat('~/.claude/check')",
        "os.path.realpath('~/.claude/check')",
        "Path('~/.claude/check').exists()",
        "Path('~/.claude/check').resolve()",
    ] {
        let source = format!(
            "import os\nfrom pathlib import Path\n{expression}\nos.listdir('~/.claude/list')",
        );
        let got = read_python(&source, "fixture.py", 1, &mut Budget::default()).findings;
        assert_eq!(got.reads.len(), 1, "{expression}: {got:?}");
        assert_eq!(got.reads[0].name, "~/.claude/list");
        assert_eq!(got.reads[0].line, 4);
        assert!(got.unfollowed.is_empty(), "{expression}: {got:?}");
    }
}
