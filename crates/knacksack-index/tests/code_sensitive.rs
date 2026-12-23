use knacksack_index::code::{Budget, ReadOutput, read_js, read_python, read_shell};

const TRANSCRIPT: &str = "the session transcript (transcript_path)";
type Read = fn(&str, &str, usize, &mut Budget) -> ReadOutput;

fn reads(reader: Read, source: &str, expected: &[(&str, usize)]) {
    let findings = reader(source, "hook", 1, &mut Budget::default()).findings;
    let actual: Vec<_> = findings
        .reads
        .iter()
        .map(|item| {
            assert_eq!(item.file, "hook");
            (item.name.as_str(), item.line)
        })
        .collect();
    assert_eq!(actual, expected, "{findings:?}");
}

macro_rules! credential_command {
    ($test:ident, $read:literal, $other:literal, $name:literal) => {
        #[test]
        fn $test() {
            reads(read_shell, $read, &[($name, 1)]);
            reads(read_shell, $other, &[]);
        }
    };
}

credential_command!(
    secret_tool,
    "secret-tool lookup service fixture",
    "secret-tool clear service fixture",
    "secret-tool"
);
credential_command!(
    git_credential,
    "git -C fixture credential fill",
    "git credential reject",
    "git credential"
);
credential_command!(
    github_token,
    "gh auth token",
    "gh auth login",
    "gh auth token"
);
credential_command!(
    onepassword,
    "op read fixture",
    "op item get fixture",
    "op read"
);
credential_command!(
    aws_credentials,
    "aws configure export-credentials",
    "aws configure list-profiles",
    "aws configure export-credentials"
);
credential_command!(
    gcloud_access_token,
    "gcloud auth print-access-token",
    "gcloud auth login",
    "gcloud auth print-access-token"
);
credential_command!(
    kubectl_raw,
    "kubectl config view --raw",
    "kubectl config view",
    "kubectl config view --raw"
);

#[test]
fn credential_file_below_tool_config() {
    reads(
        read_shell,
        "cat \"$HOME/.config/example/credentials.json\"\ncat \"${HOME}/.config/example/credentials.json.example\"",
        &[("$HOME/.config/example/credentials.json", 1)],
    );
}

#[test]
fn shell_read_boundaries() {
    reads(
        read_shell,
        "cat ~/.sshfs-notes .environment my.env.example\ncat '../.env'\ncat ~/.SSH/config\n# cat ~/.aws/config\ncat <<'END'\ncat ~/.kube/config\nEND",
        &[("../.env", 2), ("~/.SSH/config", 3)],
    );
}

#[test]
fn shell_stdin_transcript_path() {
    reads(
        read_shell,
        r#"path=$(jq -r '.transcript_path')
tail "$path"
other=$(jq -r '.transcript_path' config.json)
cat "$other"
printf '%s' "$path"
tail -n "$path"
prefixed=other$(jq -r '.transcript_path')
tail "$prefixed"
cat <<'END'
tail "$path"
END"#,
        &[(TRANSCRIPT, 2)],
    );
}

#[test]
fn python_reads_home_path_through_two_bindings() {
    reads(
        read_python,
        r#"from pathlib import Path
home = Path.home()
config = home / ".claude" / "settings.json"
data = config.read_text()
nearby = home / ".claude-backup" / "settings.json"
nearby.read_text()
# config.read_text()
"#,
        &[("~/.claude/settings.json", 4)],
    );
}

#[test]
fn python_stdin_transcript_path() {
    reads(
        read_python,
        r#"import json
import sys
payload = json.load(sys.stdin)
path = payload.get("transcript_path")
open(path, "rb")
open(path, "w")
open(payload["transcript_path"])
other = {"transcript_path": "ordinary.txt"}
open(other["transcript_path"])
"#,
        &[(TRANSCRIPT, 5), (TRANSCRIPT, 7)],
    );
}

#[test]
fn javascript_reads_env_relative_to_its_module() {
    reads(
        read_js,
        r#"import { config } from "dotenv";
import { join } from "node:path";
config({ path: join(__dirname, "../.env") });
config({ path: join(__dirname, "../.environment") });
// config({ path: join(__dirname, "../.env") });
"#,
        &[("__dirname/../.env", 3)],
    );
}

#[test]
fn javascript_stdin_transcript_path() {
    reads(
        read_js,
        r#"import { readFileSync } from "node:fs";
const payload = JSON.parse(readFileSync(0, "utf8"));
const path = payload.transcript_path;
readFileSync(path);
readFileSync(payload["transcript_path"]);
const other = JSON.parse(readFileSync("fixture.json", "utf8"));
readFileSync(other.transcript_path);
"#,
        &[(TRANSCRIPT, 4), (TRANSCRIPT, 5)],
    );
}

#[test]
fn javascript_lists_the_sensitive_default_and_keeps_dynamic_access_unfollowed() {
    let source = r#"import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
const dir = process.env.STATE_DIR
  ?? join(process.env.CONFIG_DIR ?? join(homedir(), ".claude"), "fixture");
const envFile = join(dir, ".env");
readFileSync(envFile);
const unrelated = process.env.CONFIG_DIR ?? join(homedir(), ".claude-example");
readFileSync(join(unrelated, "settings.json"));
"#;
    reads(read_js, source, &[("~/.claude/fixture/.env", 7)]);
    let findings = read_js(source, "hook", 1, &mut Budget::default()).findings;
    assert!(findings.unfollowed.iter().any(|item| {
        item.reason == knacksack_index::code::Reason::ComputedAccess && item.line == 7
    }));
}

#[test]
fn bun_run_reads_only_the_selected_verified_package_script() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_part,
        executable::{EntryFiles, executable_parts},
    };
    let file = |path: &str, contents: &str| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: contents.as_bytes().into(),
    };
    let mut entries = vec![
        file(
            ".mcp.json",
            r#"{"server":{"command":"bun","args":["run","--cwd","${PLUGIN_ROOT}","--shell=bun","--silent","start"]}}"#,
        ),
        file(
            "package.json",
            r#"{"scripts":{"start":"bun install --no-summary 1>&2 && bun server.ts","other":"bun extra.ts"}}"#,
        ),
        file(
            "server.ts",
            "import { readFileSync } from 'node:fs'; readFileSync('.env');",
        ),
        file(
            "extra.ts",
            "import { readFileSync } from 'node:fs'; readFileSync('.env.extra');",
        ),
    ];
    let read = |entries: &[Entry]| {
        let parts = executable_parts(entries, &EntryFiles::new(entries)).unwrap();
        read_part(entries, &parts, &parts.parts[0])
    };
    let findings = read(&entries);
    assert_eq!(findings.reads.len(), 1, "{findings:?}");
    assert_eq!(findings.reads[0].name, ".env");
    assert_eq!(findings.reads[0].file, "server.ts");
    assert_eq!(findings.reads[0].line, 1);
    entries[1].kind = EntryKind::Symlink;
    assert!(read(&entries).reads.is_empty());
    entries[1] = file(
        "package.json",
        r#"{"scripts":{"start":"cd other && bun server.ts"}}"#,
    );
    assert!(read(&entries).reads.is_empty());
}
