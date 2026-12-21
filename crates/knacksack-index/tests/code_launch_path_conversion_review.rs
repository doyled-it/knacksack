mod common;

use common::{findings, hook_command};

#[test]
fn shell_path_conversions_do_not_read_sensitive_contents() {
    for command in [
        "cygpath -u",
        "realpath",
        "readlink",
        "basename",
        "dirname",
        "pwd -P",
    ] {
        let command = format!(r#"{command} "$HOME/.claude""#);
        let got = findings(&hook_command(&command, vec![]));
        assert!(got.reads.is_empty(), "{command}: {got:?}");
        assert!(got.unfollowed.is_empty(), "{command}: {got:?}");
        assert!(
            got.env.iter().any(|item| item.name == "HOME"),
            "{command}: {got:?}"
        );
    }
}
