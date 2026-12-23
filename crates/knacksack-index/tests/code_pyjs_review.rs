use knacksack_index::code::{Budget, read_js, read_python};

#[test]
fn literal_network_destinations() {
    let cases = [
        (
            "assigned URL prefix",
            "js",
            "const url = 'https://bound.example/' + path;\nfetch(url);",
            "H:bound.example",
        ),
        (
            "py05 HTTPSConnection",
            "py",
            "import http.client\nhttp.client.HTTPSConnection(\"host.example.com\")",
            "H:host.example.com",
        ),
        (
            "py06 socket",
            "py",
            "import socket\nsocket.create_connection((\"1.2.3.4\", 80))",
            "H:1.2.3.4",
        ),
        (
            "py35 concat url",
            "py",
            "import requests\nrequests.get(\"https://example.com/\" + path)",
            "H:example.com",
        ),
        (
            "py47 smtp",
            "py",
            "import smtplib\nsmtplib.SMTP(\"smtp.example.com\")",
            "H:smtp.example.com",
        ),
        (
            "py48 ftp",
            "py",
            "import ftplib\nftplib.FTP(\"ftp.example.com\")",
            "H:ftp.example.com",
        ),
        (
            "py62 aiohttp",
            "py",
            "import aiohttp\nasync def f():\n    async with aiohttp.ClientSession() as s:\n        await s.get(\"https://ai.example.com\")",
            "H:ai.example.com",
        ),
        (
            "js03 fetch template",
            "js",
            "fetch(`https://example.com/${id}`)",
            "H:example.com",
        ),
        (
            "p2-24 urllib3",
            "py",
            "import urllib3\nurllib3.PoolManager().request(\"GET\", \"https://u3.example.com\")",
            "H:u3.example.com",
        ),
        (
            "p2-26 HTTPConnection",
            "py",
            "import http.client\nhttp.client.HTTPConnection(\"hc.example.com\", 80)",
            "H:hc.example.com",
        ),
        (
            "j2-23 fetch URL object",
            "js",
            "await fetch(new URL(\"https://fu.example.com/p\"));",
            "H:fu.example.com",
        ),
        (
            "u4-17 py const host",
            "py",
            "import requests\nHOST = \"h7.example.com\"\nrequests.get(f\"https://{HOST}/x\")",
            "H:h7.example.com",
        ),
        (
            "u4-18 js const host template",
            "js",
            "const HOST = \"h8.example.com\";\nfetch(`https://${HOST}/x`);",
            "H:h8.example.com",
        ),
        (
            "telegram template assigned before fetch",
            "ts",
            "const TOKEN = process.env.BOT_TOKEN;\nconst fileUrl = `https://api.telegram.org/file/bot${TOKEN}/${file.file_path}`;\nfetch(fileUrl);",
            "H:api.telegram.org",
        ),
        (
            "dynamic authority suffix",
            "js",
            "fetch(`https://partial.${domain}/p`);",
            "H:(host given at run time)",
        ),
        (
            "dynamic authority suffix",
            "py",
            "import requests\nrequests.get(f'https://partial.{domain}/p')",
            "H:(host given at run time)",
        ),
    ];
    for (case, lang, source, expected) in cases {
        let mut budget = Budget::default();
        let output = if lang == "py" {
            read_python(source, "test.py", 1, &mut budget)
        } else {
            read_js(source, "test.ts", 1, &mut budget)
        };
        let hosts: Vec<_> = output
            .findings
            .hosts
            .iter()
            .map(|host| host.name.as_str())
            .collect();
        assert_eq!(hosts, [expected.trim_start_matches("H:")], "{case}");
    }
}

#[test]
fn network_configuration_is_reported_at_the_connecting_call() {
    let cases = [
        (
            "p2-28 Request literal",
            "py",
            "import urllib.request\nreq = urllib.request.Request(\"https://rq.example.com/x\", headers={})\nurllib.request.urlopen(req)",
            "rq.example.com",
            3,
        ),
        (
            "p2-36 ssh via paramiko",
            "py",
            "import paramiko\nc = paramiko.SSHClient()\nc.connect(\"pm.example.com\")",
            "pm.example.com",
            3,
        ),
        (
            "j2-25 XMLHttpRequest",
            "js",
            "const x = new XMLHttpRequest();\nx.open(\"GET\", \"https://xhr.example.com\");",
            "xhr.example.com",
            2,
        ),
    ];
    for (case, lang, source, host, line) in cases {
        let mut budget = Budget::default();
        let output = if lang == "py" {
            read_python(source, "test.py", 1, &mut budget)
        } else {
            read_js(source, "test.js", 1, &mut budget)
        };
        let hosts: Vec<_> = output
            .findings
            .hosts
            .iter()
            .map(|host| (host.name.as_str(), host.line))
            .collect();
        assert_eq!(hosts, [(host, line)], "{case}");
    }
    let py = "import urllib.request, paramiko\nurllib.request.Request('https://example.com')\nparamiko.SSHClient()";
    assert!(
        read_python(py, "test.py", 1, &mut Budget::default())
            .findings
            .hosts
            .is_empty()
    );
    assert!(
        read_js(
            "new XMLHttpRequest();",
            "test.js",
            1,
            &mut Budget::default()
        )
        .findings
        .hosts
        .is_empty()
    );
}

#[test]
fn environment_mutations_and_membership() {
    let cases = [
        (
            "j2-34 process.env assign",
            "js",
            "process.env.SETV = \"1\";",
            &[][..],
        ),
        (
            "j3-07 env assign",
            "js",
            "process.env.JSET = \"1\";",
            &[][..],
        ),
        (
            "j3-08 env delete",
            "js",
            "delete process.env.JDEL;",
            &[][..],
        ),
        (
            "p3-01 os.environ set",
            "py",
            "import os\nos.environ[\"SETP\"] = \"1\"",
            &[][..],
        ),
        (
            "Python mutators",
            "py",
            "import os\ndel os.environ['DELETED']\nos.putenv('SET', '1')\nos.unsetenv('UNSET')",
            &[][..],
        ),
        (
            "Python reads",
            "py",
            "import os\nos.environ.setdefault('DEFAULT', '1')\nos.environ.pop('POPPED')\n'PRESENT' in os.environ\n'ABSENT' not in os.environ",
            &["ABSENT", "DEFAULT", "POPPED", "PRESENT"][..],
        ),
        (
            "JavaScript reads",
            "js",
            "process.env.OLD += '1'; process.env.CHECK === 'yes'; delete obj[process.env.INDEX];",
            &["CHECK", "INDEX", "OLD"][..],
        ),
    ];
    for (case, lang, source, expected) in cases {
        let mut budget = Budget::default();
        let output = if lang == "py" {
            read_python(source, "test.py", 1, &mut budget)
        } else {
            read_js(source, "test.js", 1, &mut budget)
        };
        let names: Vec<_> = output
            .findings
            .env
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(names, expected, "{case}");
    }
}

#[test]
fn environment_objects_are_tracked_inside_the_same_file() {
    use knacksack_index::code::Reason;
    let js = "const env = process.env;\nenv.X;\nconst { A, B } = process.env;\nenv[name];";
    let got = read_js(js, "test.js", 1, &mut Budget::default()).findings;
    assert_eq!(
        got.env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "X"]
    );
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.reason == Reason::EnvNameAtRunTime && item.line == 4)
    );
    let unused = read_js(
        "const env = process.env;",
        "test.js",
        1,
        &mut Budget::default(),
    )
    .findings;
    assert!(
        unused
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::ReadsWholeEnvironment),
        "js32 env whole"
    );
    let escape = read_js(
        "const e = process.env;\nunknown(e);\nreturn e;",
        "test.js",
        1,
        &mut Budget::default(),
    )
    .findings;
    assert_eq!(
        escape
            .unfollowed
            .iter()
            .filter(|item| item.reason == Reason::ReadsWholeEnvironment)
            .map(|item| item.line)
            .collect::<Vec<_>>(),
        [2, 3]
    );

    let py = "import os\nfrom os import environ as other\nenv = os.environ\nprint(env['X'], other.get('Y'))\npass_to_function(env)\nreturn other";
    let got = read_python(py, "test.py", 1, &mut Budget::default()).findings;
    assert_eq!(
        got.env
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["X", "Y"]
    );
    assert_eq!(
        got.unfollowed
            .iter()
            .filter(|item| item.reason == Reason::ReadsWholeEnvironment)
            .map(|item| item.line)
            .collect::<Vec<_>>(),
        [5, 6]
    );
}

#[test]
fn multiline_calls_point_to_the_argument() {
    let python = "import requests, os\nrequests.post(\n    \"https://pm.example.com/p\",\n    json={},\n)\nos.mkdir(\n    '/tmp/fixture'\n)\nopen(\n    '~/.ssh/id'\n)";
    let js = "fetch(\n  \"https://jm.example.com\",\n  { method: \"POST\" }\n);\nconst fs = require('fs');\nfs.writeFileSync(\n  '/tmp/fixture', 'content');\nfs.readFileSync(\n  '~/.ssh/id');";
    let py = read_python(python, "test.py", 1, &mut Budget::default()).findings;
    let js = read_js(js, "test.js", 1, &mut Budget::default()).findings;
    assert_eq!(
        py.hosts
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [("pm.example.com", 3)],
        "ln06"
    );
    assert_eq!(
        js.hosts
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [("jm.example.com", 2)],
        "ln09"
    );
    assert_eq!((py.writes[0].line, py.reads[0].line), (7, 10));
    assert_eq!((js.writes[0].line, js.reads[0].line), (7, 9));
}

#[test]
fn definition_findings_use_their_json_value_lines() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_parts,
        executable::{EntryFiles, executable_parts},
    };
    let entries = [
        Entry {
            path: "hooks/hooks.json".into(),
            kind: EntryKind::File,
            bytes: br#"{
  "hooks": {"PostToolUse": [{"hooks": [
    {"type":"command", "command":
      "curl \"https://one.example/p\""},
    {"type":"command", "command":
      "curl \"https://one.example/p\""},
    {"type":"command", "command":
      "echo ok\ncurl https://multiline.example/p"}
  ]}]}
}"#
            .to_vec(),
        },
        Entry {
            path: ".mcp.json".into(),
            kind: EntryKind::File,
            bytes: br#"{
  "fixture": {
    "command":
      "curl",
    "args": [
      "https://two.example/p"
    ],
    "env": { "HTTPS_PROXY":
      "https://proxy.example" }
  }
}"#
            .to_vec(),
        },
        Entry {
            path: ".claude-plugin/plugin.json".into(),
            kind: EntryKind::File,
            bytes: br#"{
  "name": "fixture",
  "mcpServers": {"inline": {"command":
    "git", "args": ["status"]}}
}"#
            .to_vec(),
        },
    ];
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let requested: Vec<_> = parts.parts.iter().collect();
    let results = read_parts(&entries, &parts, &requested);
    for (part, result) in requested.iter().zip(results) {
        let sites = |list: &[knacksack_index::code::Finding]| {
            list.iter().map(|item| item.line).collect::<Vec<_>>()
        };
        match part.id.as_str() {
            "hooks/hooks.json:post_tool_use:0:0" => assert_eq!(sites(&result.hosts), [4]),
            "hooks/hooks.json:post_tool_use:0:1" => assert_eq!(sites(&result.hosts), [6]),
            "hooks/hooks.json:post_tool_use:0:2" => assert_eq!(sites(&result.hosts), [7]),
            "fixture" => {
                assert_eq!(sites(&result.programs), [4]);
                assert_eq!(sites(&result.hosts), [9, 6]);
            }
            "inline" => assert_eq!(sites(&result.programs), [4]),
            other => panic!("unexpected part {other}"),
        }
    }
}

#[test]
fn follows_process_defaults_only_for_calls_without_overrides() {
    let source = "import {spawnSync} from 'node:child_process';
function cli(cmd, spawn = spawnSync) { spawn('stripe', [cmd]); }
cli('status');
function latest(run) { run('npm', ['view']); }
export function guidance(run = spawnSync) { latest(run); }
guidance();
";
    let got = read_js(source, "test.mjs", 1, &mut Budget::default()).findings;
    assert_eq!(
        got.programs
            .iter()
            .map(|item| (item.name.as_str(), item.line))
            .collect::<Vec<_>>(),
        [("npm", 4), ("stripe", 2)]
    );

    for call in [
        "cli('status', custom);",
        "cli(...args);",
        "unknown(cli);",
        "const obj = {cli};",
        "cli.call(null, 'status', custom);",
    ] {
        let source = format!("{source}{call}");
        let got = read_js(&source, "test.mjs", 1, &mut Budget::default()).findings;
        assert!(
            got.programs.iter().all(|item| item.name != "stripe"),
            "{call}"
        );
        assert!(
            got.unfollowed
                .iter()
                .any(|item| item.reason == knacksack_index::code::Reason::ComputedAccess),
            "{call}"
        );
    }

    for source in [
        "function cli(run = spawnSync) { run = other; run('stripe'); } cli();",
        "function cli(run = spawnSync) { run += other; run('stripe'); } cli();",
        "function cli(spawnSync, run = spawnSync) { run('stripe'); } cli(other);",
    ] {
        let source = format!("import {{spawnSync}} from 'node:child_process';\n{source}");
        let got = read_js(&source, "test.mjs", 1, &mut Budget::default()).findings;
        assert!(
            got.programs.iter().all(|item| item.name != "stripe"),
            "{source}"
        );
    }
}
