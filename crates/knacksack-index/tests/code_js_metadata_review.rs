use knacksack_index::code::{Budget, read_js};

#[test]
fn filesystem_metadata_checks_leave_sensitive_read_findings_to_content_and_listings() {
    for method in [
        "realpathSync",
        "statSync",
        "lstatSync",
        "existsSync",
        "accessSync",
    ] {
        let source = format!(
            "const fs = require('node:fs');\nfs.{method}('~/.claude/check');\nfs.readdirSync('~/.claude/list');",
        );
        let got = read_js(&source, "fixture.ts", 1, &mut Budget::default()).findings;
        assert_eq!(got.reads.len(), 1, "{method}: {got:?}");
        assert_eq!(got.reads[0].name, "~/.claude/list");
        assert_eq!(got.reads[0].line, 3);
    }
}
