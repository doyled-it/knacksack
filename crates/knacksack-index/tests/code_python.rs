use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{Budget, CodeFindings, EdgeKind, Finding, Reason, read_part, read_python, read_shell},
    executable::{EntryFiles, executable_parts},
};

#[test]
fn package_root_variables_are_not_environment_findings_in_python() {
    let got = read_python(
        "import os\nprint(os.environ['CLAUDE_PLUGIN_ROOT'], os.getenv('PLUGIN_ROOT'))",
        "hook.py",
        1,
        &mut Budget::default(),
    )
    .findings;
    assert!(got.env.is_empty(), "{got:?}");
    assert!(got.unfollowed.is_empty(), "{got:?}");
}

fn script(path: &str, text: &str) -> CodeFindings {
    let entries = [
        Entry {
            path: ".mcp.json".into(),
            kind: EntryKind::File,
            bytes: serde_json::to_vec(
                &serde_json::json!({"fixture":{"command":format!("./{path}")}}),
            )
            .unwrap(),
        },
        Entry {
            path: path.into(),
            kind: EntryKind::File,
            bytes: text.as_bytes().to_vec(),
        },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    read_part(&entries, &parts, &parts.parts[0])
}

fn names(items: &[Finding]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

#[test]
fn hook_reads_the_data_directory_and_writes_a_json_note() {
    let got = script(
        "hook.py",
        r#"import json
import os
with open(os.environ["CLAUDE_PLUGIN_DATA"] + "/note.json", "w") as note:
    json.dump({"status": "ready"}, note)
"#,
    );
    assert_eq!(names(&got.env), ["CLAUDE_PLUGIN_DATA"]);
    assert_eq!(
        got.writes,
        [Finding {
            name: "$CLAUDE_PLUGIN_DATA/note.json".into(),
            file: "hook.py".into(),
            line: 3,
        }]
    );
    assert!(got.hosts.is_empty());
    assert!(!got.writes.is_empty());
    assert_eq!(
        got.programs,
        [Finding {
            name: "hook.py".into(),
            file: ".mcp.json".into(),
            line: 1,
        }]
    );
    assert!(!got.env.is_empty());
    assert!(got.reads.is_empty());
    assert!(got.unfollowed.is_empty());
}

#[test]
fn identifies_literal_program_and_an_unfollowed_computed_command() {
    let got = script(
        "hook.py",
        r#"import subprocess as sp
import sys
sp.run(["git", "status"], capture_output=True)
cmd = ["git"] + sys.argv[1:]
sp.run(cmd)
"#,
    );
    assert_eq!(
        names(&got.programs),
        ["(a program chosen at run time)", "git", "hook.py"]
    );
    let launcher = &got.programs[2];
    assert_eq!((launcher.file.as_str(), launcher.line), (".mcp.json", 1));
    assert_eq!(got.unfollowed.len(), 1);
    assert_eq!(got.unfollowed[0].reason, Reason::CommandBuiltAtRunTime);
    assert_eq!(got.unfollowed[0].line, 5);
    assert!(!got.unfollowed.is_empty());
    assert!(!got.programs.is_empty());
}

#[test]
fn literal_url_is_a_contact_and_prose_url_is_a_mention() {
    let got = script(
        "hook.py",
        r#"from requests import post as send
"""See https://docs.example.com/api"""
send(
    "https://api.example.com/x",
    json={"text": "https://example.com/payload"},
)
"#,
    );
    assert_eq!(names(&got.hosts), ["api.example.com"]);
    assert_eq!(
        names(&got.mentions),
        [
            "https://docs.example.com/api",
            "https://example.com/payload"
        ]
    );
    assert_eq!(got.hosts[0].line, 4);
    assert!(got.unfollowed.is_empty());
}

#[test]
fn computed_access_and_unknown_installed_imports_are_unfollowed() {
    let got = script(
        "hook.py",
        r#"import os, installed_module
getattr(os, "sys" + "tem")
globals()[name]
getattr(os, "system")
"#,
    );
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::UnknownPackage, 1),
            (Reason::ComputedAccess, 2),
            (Reason::ComputedAccess, 3)
        ]
    );
}

#[test]
fn lexer_handles_shebang_continuations_comments_and_string_prefixes() {
    let got = script(
        "hook",
        "#!/usr/bin/env -S python3 -u\nimport subprocess as sp # subprocess.run(['wrong'])\nsp.\\\nrun([r'git', b'status', rb'--short', u'--ignored'])\nsp.run(f'{command}')\n",
    );
    assert_eq!(
        names(&got.programs),
        ["(a program chosen at run time)", "git", "hook"]
    );
    assert_eq!(got.programs[1].line, 3);
    let launcher = &got.programs[2];
    assert_eq!((launcher.file.as_str(), launcher.line), (".mcp.json", 1));
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::CommandBuiltAtRunTime && item.line == 5)
    );
}

#[test]
fn follows_one_level_of_literal_constants_and_rejects_rebinding() {
    let got = script(
        "hook.py",
        r#"from subprocess import run
cmd = ["git", "status"]
run(cmd)
other = cmd
run(other)
changed = ["wrong"]
changed.append(input())
run(changed)
twice = ["wrong"]
twice = ["other"]
run(twice)
"#,
    );
    assert_eq!(
        names(&got.programs),
        [
            "(a program chosen at run time)",
            "(a program chosen at run time)",
            "(a program chosen at run time)",
            "git",
            "hook.py",
        ]
    );
    let launcher = &got.programs[4];
    assert_eq!((launcher.file.as_str(), launcher.line), (".mcp.json", 1));
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::CommandBuiltAtRunTime, 5),
            (Reason::CommandBuiltAtRunTime, 8),
            (Reason::CommandBuiltAtRunTime, 11)
        ]
    );
}

#[test]
fn path_methods_require_path_receivers_and_move_reports_both_paths() {
    let got = script(
        "hook.py",
        r#"from pathlib import Path as P
from shutil import copyfile
import sys
p = P("old")
p.rename("new")
P("note").open(mode="w")
P("gone").unlink()
anything.write_text("ignored")
copyfile("read", "copy")
open("just-reading", "rb")
print("text", file=sys.stderr)
"#,
    );
    assert_eq!(names(&got.writes), ["copy", "gone", "new", "note", "old"]);
    // The unresolved receiver of write_text could be a path chosen at runtime.
    assert_eq!(got.unfollowed.len(), 1);
    assert_eq!(got.unfollowed[0].reason, Reason::ComputedAccess);
    assert_eq!(got.unfollowed[0].line, 8);
}

#[test]
fn sensitive_reads_use_recognized_home_forms_and_dynamic_reads_are_unfollowed() {
    let got = script(
        "hook.py",
        r#"from pathlib import Path
import os
open(Path.home() / ".ssh/id")
open(os.path.expanduser("~/.aws/config"))
open(os.environ["HOME"] + "/.netrc")
Path("~/.gnupg").expanduser().read_bytes()
Path("dir/.env.local").read_text()
open(path)
"#,
    );
    assert_eq!(
        names(&got.reads),
        [
            "dir/.env.local",
            "~/.aws/config",
            "~/.gnupg",
            "~/.netrc",
            "~/.ssh/id"
        ]
    );
    assert_eq!(names(&got.env), ["HOME"]);
    assert!(got.writes.is_empty());
    assert_eq!(got.unfollowed[0].reason, Reason::ComputedAccess);
    assert_eq!(got.unfollowed[0].line, 8);
}

#[test]
fn distinguishes_environment_names_parameters_and_whole_reads() {
    let got = script(
        "hook.py",
        r#"from os import environ as e
import os
e["lower_case"]
e.get("TOKEN")
e.pop(key)
for key in e:
    pass
e.copy()
dict(e)
env.get("fallback")
def example(environment):
    return environment.get("parameter")
environment.get("outside")
os.putenv("WRITTEN", "value")
"#,
    );
    assert_eq!(
        names(&got.env),
        ["TOKEN", "fallback", "lower_case", "outside"]
    );
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::ReadsWholeEnvironment, 6),
            (Reason::ReadsWholeEnvironment, 8),
            (Reason::ReadsWholeEnvironment, 9),
            (Reason::EnvNameAtRunTime, 5),
            (Reason::EnvironmentPassedIn, 12),
        ]
    );
}

#[test]
fn embedded_python_has_shell_file_evidence_and_malformed_input_is_unfollowed() {
    let got = read_shell(
        "python3 - <<'PY'\nimport requests\nrequests.get('https://api.example.com/x')\nPY\npython3 -c 'open('\n",
        "hook.sh",
        10,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings.hosts,
        [Finding {
            name: "api.example.com".into(),
            file: "hook.sh".into(),
            line: 12
        }]
    );
    assert_eq!(
        got.findings
            .unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [(Reason::RunsThroughAWrapper, 14), (Reason::FileNotRead, 14)]
    );
}

#[test]
fn literal_process_downloads_report_a_program_network_and_uncertainty() {
    let got = script(
        "hook.py",
        "import subprocess, os\nsubprocess.run(['uv', 'run', '--with', 'package', 'runner'])\nos.system('pip install package')",
    );
    assert_eq!(names(&got.programs), ["hook.py", "pip", "uv"]);
    let launcher = &got.programs[0];
    assert_eq!((launcher.file.as_str(), launcher.line), (".mcp.json", 1));
    assert_eq!(
        names(&got.hosts),
        ["(host given at run time)", "(host given at run time)"]
    );
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [(Reason::DownloadsAndRuns, 2), (Reason::DownloadsAndRuns, 3)]
    );
}

#[test]
fn collects_relative_import_and_literal_script_edges() {
    let got = read_python(
        "from .helper import work as job\nfrom .. import (common,)\nimport installed\n\
         import subprocess, os\nsubprocess.run(['python3', './child.py'])\n\
         os.system('./hook.sh --quiet')\nos.execv('python3', ['python3', 'exec_child.py'])\n",
        "pkg/sub/main.py",
        20,
        &mut Budget::default(),
    );
    assert_eq!(
        got.edges
            .iter()
            .filter(|edge| !matches!(edge.kind, EdgeKind::PythonImport { required: false }))
            .map(|edge| (edge.path.as_str(), edge.file.as_str(), edge.line))
            .collect::<Vec<_>>(),
        [
            ("../common", 21),
            ("./helper", 20),
            ("child.py", 24),
            ("exec_child.py", 26),
            ("hook.sh", 25),
        ]
        .map(|(path, line)| (path, "pkg/sub/main.py", line))
    );
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn recognizes_request_url_after_the_method_and_uses_the_runtime_host_for_variables() {
    let got = read_python(
        "import requests\nrequests.request('POST', 'https://fixed.example/v1')\n\
         requests.post(url=url)\nrequests.post(url='https://kw.example')\n",
        "client.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        names(&got.findings.hosts),
        ["(host given at run time)", "fixed.example", "kw.example"]
    );
    assert!(got.findings.mentions.is_empty());
}

#[test]
fn understands_home_path_joins_and_sensitive_copy_sources() {
    let got = read_python(
        r#"import os, shutil
from pathlib import Path
open(os.path.join(os.path.expanduser("~"), ".ssh", "config"))
shutil.copyfile(Path.home().joinpath(".aws", "credentials"), "backup")
"#,
        "paths.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        names(&got.findings.reads),
        ["~/.aws/credentials", "~/.ssh/config"]
    );
    assert_eq!(names(&got.findings.writes), ["backup"]);
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn keeps_the_alias_at_each_call_and_recognizes_annotated_command_constants() {
    let got = read_python(
        "from subprocess import run as launch\ncommand: list[str] = ['git', 'status']\n\
         launch(command)\nfrom asyncio import create_subprocess_exec as launch\n\
         launch('python3', 'second.py')\n",
        "hook.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.programs), ["git", "python3"]);
    assert_eq!(
        got.edges
            .iter()
            .filter(|edge| matches!(edge.kind, EdgeKind::Script { .. }))
            .map(|edge| edge.path.as_str())
            .collect::<Vec<_>>(),
        ["second.py"]
    );
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn distinguishes_kept_temporary_paths_from_default_cleanup() {
    let got = read_python(
        "import tempfile\n\
         tempfile.NamedTemporaryFile(dir='kept', delete=False)\n\
         tempfile.NamedTemporaryFile(dir='default')\n\
         tempfile.TemporaryDirectory(dir='removed', delete=True)\n\
         tempfile.mkdtemp(dir='directory')\n",
        "temp.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.writes), ["directory", "kept"]);
}

#[test]
fn streams_are_not_file_writes() {
    let got = read_python(
        "import json, pickle, shutil\nfrom sys import stdout as out\nimport sys\n\
         json.dump({}, out)\npickle.dump({}, sys.stderr)\n\
         shutil.copyfileobj(source, out)\n",
        "streams.py",
        1,
        &mut Budget::default(),
    );
    assert!(got.findings.writes.is_empty());
}

#[test]
fn callable_bindings_and_literal_imports_keep_call_site_evidence() {
    let got = read_python(
        "import subprocess, importlib\nlaunch = subprocess.run\nlaunch(['git', 'status'])\n\
         __import__('os').system('git status')\n\
         importlib.import_module('subprocess').run(['git', 'status'])\n",
        "bindings.py",
        10,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings.programs,
        [12, 13, 14].map(|line| Finding {
            name: "git".into(),
            file: "bindings.py".into(),
            line,
        })
    );
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn marks_unfollowed_callable_references_and_module_namespaces() {
    let got = read_python(
        "import os, sys\ncallbacks = [os.system]\n(os.system)('git status')\n\
         @os.system\ndef task(): pass\nvars(os)['system']\nsys.modules['os']\n\
         os.__dict__['system']\nsys.argv[1:]\n",
        "references.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings
            .unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [2, 3, 4, 6, 7, 8].map(|line| (Reason::ComputedAccess, line))
    );
}

#[test]
fn star_import_marks_uncertainty_and_reads_known_calls() {
    let got = read_python(
        "from subprocess import *\ncheck_output(['git', 'status'])\n",
        "star.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.programs), ["git"]);
    assert_eq!(got.findings.unfollowed.len(), 1);
    assert_eq!(got.findings.unfollowed[0].reason, Reason::ComputedAccess);
    assert_eq!(got.findings.unfollowed[0].line, 1);
}

#[test]
fn distinguishes_python_archive_and_descriptor_modes() {
    let got = read_python(
        "import os, zipfile, tarfile\nfrom os import O_RDONLY, O_WRONLY\n\
         os.open('~/.ssh/id', O_RDONLY)\nos.open('out', (O_WRONLY | os.O_CREAT))\n\
         os.open('out', flags)\nzipfile.ZipFile('~/.ssh/archive.zip')\n\
         tarfile.open(name='out.tar', mode='w:gz')\n",
        "modes.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.writes), ["out", "out.tar"]);
    assert_eq!(
        names(&got.findings.reads),
        ["~/.ssh/archive.zip", "~/.ssh/id"]
    );
    assert_eq!(got.findings.unfollowed.len(), 1);
    assert_eq!(got.findings.unfollowed[0].reason, Reason::ComputedAccess);
    assert_eq!(got.findings.unfollowed[0].line, 5);
}

#[test]
fn only_follows_one_callable_assignment_and_tracks_module_aliases() {
    let got = read_python(
        "import os\nsystem = os.system\nsecond = system\nsecond('git status')\n\
         module = os\nmodule.system('git status')\nimport installed as foreign\nforeign[key]\n",
        "references.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.programs), ["git"]);
    assert_eq!(got.findings.programs[0].line, 6);
    assert_eq!(
        got.findings
            .unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [3, 8].map(|line| (Reason::ComputedAccess, line))
    );
}

#[test]
fn reports_foreign_code_and_whole_environment_with_evidence() {
    let got = read_python(
        "from ctypes import CDLL as load\nload(None)\nimport os\n\
         os.environb\nopen('/proc/self/environ')\n",
        "reads.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(
        got.findings
            .unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::LoadsCodeAtRunTime, 1),
            (Reason::LoadsCodeAtRunTime, 2),
            (Reason::ReadsWholeEnvironment, 4),
            (Reason::ReadsWholeEnvironment, 5),
        ]
    );
}

#[test]
fn database_open_defaults_keep_read_only_and_memory_cases_clean() {
    let got = read_python(
        "import dbm, shelve, sqlite3\n\
         dbm.open('~/.ssh/cache')\nshelve.open('shelf')\n\
         sqlite3.connect(':memory:')\ndbm.open('new-cache', 'n')\n",
        "databases.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.reads), ["~/.ssh/cache"]);
    assert_eq!(names(&got.findings.writes), ["new-cache", "shelf"]);
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn marks_attributes_of_callable_references_without_flagging_plain_object_reads() {
    let got = read_python(
        "import os\nrecord.__dict__\ncallback = os.system.__call__.__call__\n",
        "references.py",
        1,
        &mut Budget::default(),
    );
    assert_eq!(got.findings.unfollowed.len(), 1);
    assert_eq!(got.findings.unfollowed[0].reason, Reason::ComputedAccess);
    assert_eq!(got.findings.unfollowed[0].line, 3);
}
