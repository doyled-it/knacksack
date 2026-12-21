use knacksack_index::code::{Budget, Finding, Language, Reason, read_js, read_shell};

#[test]
fn package_root_variables_are_not_environment_findings_in_javascript() {
    let got =
        js("console.log(process.env.PLUGIN_ROOT);\nconst { CLAUDE_PLUGIN_ROOT } = process.env;")
            .findings;
    assert!(got.env.is_empty(), "{got:?}");
    assert!(got.unfollowed.is_empty(), "{got:?}");
}

#[test]
fn resolves_wrapped_callees_without_flagging_the_inner_reference() {
    for source in [
        "(0, fetch)('https://indirect.example')",
        "fetch.call(null, 'https://indirect.example')",
        "const f = fetch; f('https://indirect.example')",
        "!function(e,t){var n=e.fetch;n('https://indirect.example')}(globalThis,0)",
        "(window satisfies Window).fetch!('https://indirect.example')",
        "(<typeof globalThis>globalThis).fetch('https://indirect.example')",
    ] {
        let findings = js(source).findings;
        assert_eq!(names(&findings.hosts), ["indirect.example"], "{source}");
        assert!(
            findings.unfollowed.is_empty(),
            "{source}: {:?}",
            findings.unfollowed
        );
    }
}

#[test]
fn reports_callable_references_and_computed_runtime_members() {
    for source in [
        "handlers.push(fetch)",
        "const handlers = [require('child_process').spawn]",
        "const cp = require('child_process'); const handler = { spawn: cp.spawn };",
        "Reflect.apply(fetch, null, args)",
        "process['en' + 'v'].TOKEN",
        "const runtime = Bun; runtime['file'];",
        "const cp = require('child_process'); cp[key];",
        "unknown.fetch(url)",
        "!function(e){e.fetch(url)}(other)",
        "const unknown = e.fetch; unknown(url)",
        "const req = require; req.call(null, 'child_process')",
        "Reflect.get(process, 'env')",
        "fetch.bind(null)",
        "const fetchStyle = fetch.prototype;",
        "const client = require('installed-package'); client.fetch(url)",
    ] {
        let findings = js(source).findings;
        assert!(
            findings
                .unfollowed
                .iter()
                .any(|item| { item.reason == Reason::ComputedAccess && item.line == 1 }),
            "{source}: {:?}",
            findings.unfollowed
        );
    }
}

#[test]
fn follows_literal_loaders_and_keeps_opaque_loaders_visible() {
    let got = js("import {createRequire as make} from 'node:module';\n\
         const load = make(import.meta.url);\n\
         load('./local.cjs');\n\
         (await import('node:https')).get('https://literal.example');\n\
         process.mainModule.require(name);\n\
         import('https://remote.example/code.mjs');");
    assert_eq!(got.edges[0].path, "./local.cjs");
    assert_eq!(got.edges[0].line, 3);
    assert_eq!(names(&got.findings.hosts), ["literal.example"]);
    assert_eq!(
        got.findings
            .unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::LoadsCodeAtRunTime, 5),
            (Reason::DownloadsAndRuns, 6)
        ],
    );
}

#[test]
fn reads_literal_tagged_shell_text_with_its_source_line() {
    let got = js("import { $ as run } from 'zx';\n\
         await run\n`curl https://shell.example`;\n\
         await Bun.$`curl ${destination}`;");
    assert_eq!(got.embedded.len(), 1);
    assert_eq!(got.embedded[0].text, "curl https://shell.example");
    assert_eq!(got.embedded[0].line, 3);
    assert_eq!(names(&got.findings.hosts), ["shell.example"]);
    assert_eq!(
        got.findings.unfollowed[0].reason,
        Reason::CommandBuiltAtRunTime
    );
    assert_eq!(got.findings.unfollowed[0].line, 4);
}

#[test]
fn reads_deno_commands_socket_instances_and_explicit_dotenv_paths() {
    let got = js(
        "new Deno.Command('curl', {args: ['https://spawn.example']}).spawn();\n\
         new Deno.Command('curl', {args: ['https://output.example']}).output();\n\
         new Deno.Command('curl', {args: ['https://sync.example']}).outputSync();\n\
         const socket = new (require('node:net').Socket)();\n\
         socket.connect(80, 'socket.example');\n\
         require('dotenv').config({path: './custom/.env.production'});",
    )
    .findings;
    assert_eq!(
        names(&got.hosts),
        [
            "output.example",
            "socket.example",
            "spawn.example",
            "sync.example"
        ]
    );
    assert_eq!(names(&got.reads), ["./custom/.env.production"]);
    assert!(got.unfollowed.is_empty());
}

#[test]
fn follows_constant_home_templates_and_detects_computed_calls_after_calls() {
    let got = js(r#"const fs = require('fs')
const home = process.env.HOME
fs.readFileSync(`${home}/.ssh/id`)
fs.openSync('note', fs.constants.O_WRONLY)
getObject()[method]()
const note = 'https://mention.example'
require('child_process').exec('curl https://contact.example')"#)
    .findings;
    assert_eq!(names(&got.reads), ["~/.ssh/id"]);
    assert_eq!(names(&got.writes), ["note"]);
    assert_eq!(names(&got.mentions), ["https://mention.example"]);
    assert_eq!(names(&got.hosts), ["contact.example"]);
    assert_eq!(names(&got.env), ["HOME"]);
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [(Reason::ComputedAccess, 5)]
    );
}

#[test]
fn handles_types_without_dropping_later_runtime_code() {
    let got = js(r#"import type { Example } from './types'
interface Example
  extends
  Generic<string>
{
    callback: typeof import('./types-only')
}
type T = { cb: typeof import('./other-type') }
const a = 1 as const, fs = require('fs')
function f(arg: typeof import('./parameter')): void {
    fs.writeFileSync('note', arg)
}
const value = valueFromElsewhere as typeof import('./asserted')
fetch('https://runtime.example')"#);
    assert_eq!(names(&got.findings.writes), ["note"]);
    assert_eq!(names(&got.findings.hosts), ["runtime.example"]);
    assert!(got.edges.is_empty(), "{:?}", got.edges);
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn distinguishes_templates_regex_division_comments_and_type_syntax() {
    let got = js(r#"#!/usr/bin/env node
// fetch('https://comment.example')
/* eval('comment') */
interface Shape { fetch(value: string): void }
type Signature = typeof fetch
const fs: typeof import('fs') = require('node:fs')
const ratio = 4 / Number(2)
if (ratio) /fetch\('https:\/\/regex.example'\)/.test('ignored')
const description = `literal eval('text') ${
    `nested ${process.env.TEMPLATE}` + /}/.source
}`
const n = 4 / fetch('https://division.example')
fetch<string>('https://generic.example' as string)
fs.writeFileSync(
    'note', description
)"#)
    .findings;
    assert_eq!(names(&got.hosts), ["division.example", "generic.example"]);
    assert_eq!(names(&got.env), ["TEMPLATE"]);
    assert_eq!(names(&got.writes), ["note"]);
    assert!(got.unfollowed.is_empty(), "{:?}", got.unfollowed);
}

#[test]
fn incomplete_syntax_is_reported_conservatively_without_skipping_the_file() {
    let got = js("fetch('https://known.example'); const text = '").findings;
    assert_eq!(names(&got.hosts), ["known.example"]);
    assert!(!got.unfollowed.is_empty());
    assert!(!got.hosts.is_empty());
    assert_eq!(got.unfollowed[0].reason, Reason::ComputedAccess);
}

fn js(source: &str) -> knacksack_index::code::ReadOutput {
    read_js(source, "src/main.ts", 1, &mut Budget::default())
}

fn names(items: &[Finding]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

#[test]
fn reads_the_hook_fixture() {
    let got = js(r#"const fs = require("node:fs")
const root = process.env.CLAUDE_PLUGIN_ROOT
fs.writeFileSync("note", root)
process.stdout.write("message")
process.stderr.write("message")
console.log("message")"#)
    .findings;
    assert!(got.hosts.is_empty());
    assert!(!got.writes.is_empty());
    assert!(got.programs.is_empty());
    assert!(got.env.is_empty());
    assert!(got.reads.is_empty());
    assert_eq!(names(&got.writes), ["note"]);
    assert_eq!(
        (got.writes[0].file.as_str(), got.writes[0].line),
        ("src/main.ts", 3)
    );
}

#[test]
fn reads_the_mcp_fixture_without_inventing_writes_or_processes() {
    let got = js(
        r#"import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js"
const { API_TOKEN, REGION: region } = process.env
const server = new McpServer({ name: "example", version: "1.0.0" })
server.registerTool("status", () => ({ API_TOKEN, region }))"#,
    )
    .findings;
    assert!(got.hosts.is_empty());
    assert!(got.writes.is_empty());
    assert!(got.programs.is_empty());
    assert!(!got.env.is_empty());
    assert!(got.reads.is_empty());
    assert_eq!(names(&got.env), ["API_TOKEN", "REGION"]);
    assert!(got.unfollowed.is_empty());
}

#[test]
fn resolves_imports_requires_and_contacts_but_leaves_text_as_mentions() {
    let got = js(r#"import fetcher from "node-fetch"
import * as https from "node:https"
import {get as alias} from "https"
const { get: destructured } = require("node:https")
const loaded = await import("node:https")
fetcher("https://default.example")
https.get("https://namespace.example")
alias("https://named.example")
destructured("https://destructured.example")
loaded.get("https://dynamic-literal.example")
require("https").get("https://evil.example")
console.log("See https://mentioned.example/path")
fetch(userInput)"#)
    .findings;
    assert!(!got.hosts.is_empty());
    assert!(got.writes.is_empty());
    assert!(got.programs.is_empty());
    assert!(got.env.is_empty());
    assert!(got.reads.is_empty());
    assert_eq!(
        names(&got.hosts),
        [
            "(host given at run time)",
            "default.example",
            "destructured.example",
            "dynamic-literal.example",
            "evil.example",
            "named.example",
            "namespace.example",
        ]
    );
    assert_eq!(names(&got.mentions), ["https://mentioned.example/path"]);
}

#[test]
fn reads_all_environment_forms() {
    let got = js(r#"const env = process.env
env.FROM_ALIAS
process.env["FROM_BRACKET"]
process.env[variable]
const { NAME: renamed, OTHER } = process.env
Deno.env.get("DENO")
Bun.env.BUN
import.meta.env.META
Object.keys(process.env)
Object.entries(env)
Object.assign({}, process.env)
const copy = {...process.env}
pass(process.env)"#)
    .findings;
    assert!(got.hosts.is_empty());
    assert!(got.writes.is_empty());
    assert!(got.programs.is_empty());
    assert!(!got.env.is_empty());
    assert!(got.reads.is_empty());
    assert_eq!(
        names(&got.env),
        [
            "(whole environment)",
            "(whole environment)",
            "(whole environment)",
            "(whole environment)",
            "(whole environment)",
            "BUN",
            "DENO",
            "FROM_ALIAS",
            "FROM_BRACKET",
            "META",
            "NAME",
            "OTHER",
        ]
    );
    assert_eq!(
        got.unfollowed
            .iter()
            .map(|item| (item.reason, item.line))
            .collect::<Vec<_>>(),
        [
            (Reason::ReadsWholeEnvironment, 9),
            (Reason::ReadsWholeEnvironment, 10),
            (Reason::ReadsWholeEnvironment, 11),
            (Reason::ReadsWholeEnvironment, 12),
            (Reason::ReadsWholeEnvironment, 13),
            (Reason::EnvNameAtRunTime, 4),
        ]
    );
    let dynamic = js("process.env[key]").findings;
    assert_eq!(dynamic.unfollowed[0].reason, Reason::EnvNameAtRunTime);
    assert!(dynamic.hosts.is_empty());
    assert!(dynamic.writes.is_empty());
    assert!(dynamic.programs.is_empty());
    assert!(dynamic.reads.is_empty());
}

#[test]
fn reports_dynamic_execution_on_each_line() {
    let got = js(r#"const vm = require("vm")
eval(code)
new Function(code)
vm.runInNewContext(code)
require(name)
import(name)
obj[expr]()
globalThis["fe"+"tch"]
[].constructor.constructor
import("data:text/javascript,code")
setTimeout("code")
Reflect.get(x, expr)
const child_process = require("child_process")
const cmd = process.argv[2]
child_process.exec(cmd)"#)
    .findings;
    assert!(!got.unfollowed.is_empty());
    assert_eq!(got.unfollowed.len(), 12);
    for (reason, line) in [
        (Reason::RunsCodeBuiltAtRunTime, 2),
        (Reason::RunsCodeBuiltAtRunTime, 3),
        (Reason::RunsCodeBuiltAtRunTime, 4),
        (Reason::LoadsCodeAtRunTime, 5),
        (Reason::LoadsCodeAtRunTime, 6),
        (Reason::ComputedAccess, 7),
        (Reason::ComputedAccess, 8),
        (Reason::ComputedAccess, 9),
        (Reason::ComputedAccess, 10),
        (Reason::RunsCodeBuiltAtRunTime, 11),
        (Reason::ComputedAccess, 12),
        (Reason::CommandBuiltAtRunTime, 15),
    ] {
        assert!(
            got.unfollowed.iter().any(|item| item.reason == reason
                && item.line == line
                && item.file == "src/main.ts")
        );
    }
}

#[test]
fn resolves_read_paths_and_write_flags() {
    let got = js(r#"import os from "node:os"
import path from "path"
import { promises as files } from "fs"
const root = os.homedir()
files.readFile(path.join(root, ".ssh", "id"))
require("fs").promises.readFile(process.env.HOME + "/.aws/config")
require("fs/promises").readFile("~/.netrc")
files.open("strange/.env.local", "r")
files.open("note", "w+")
files.readFile(dynamicPath)"#)
    .findings;
    assert_eq!(
        names(&got.reads),
        [
            "strange/.env.local",
            "~/.aws/config",
            "~/.netrc",
            "~/.ssh/id"
        ]
    );
    assert_eq!(names(&got.writes), ["note"]);
    assert_eq!(names(&got.env), ["HOME"]);
    assert!(
        got.unfollowed
            .iter()
            .any(|item| item.line == 10 && item.reason == Reason::ComputedAccess)
    );
}

#[test]
fn collects_local_edges_only_and_reads_shell_commands() {
    let got = js(r#"import "./side-effect"
import { helper } from "../shared.mjs"
require("./local.cjs")
await import("./awaited.ts")
import "installed-package"
const cp = require("child_process")
cp.fork("./worker.js")
cp.spawn("node", ["./next.mts"])
cp.exec("npm install fixture")
cp.exec("curl https://shell.example")"#);
    assert_eq!(
        got.edges
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        [
            "../shared.mjs",
            "./awaited.ts",
            "./local.cjs",
            "./side-effect",
            "next.mts",
            "worker.js"
        ]
    );
    assert_eq!(
        names(&got.findings.programs),
        ["curl", "node", "node", "npm"]
    );
    assert_eq!(
        names(&got.findings.hosts),
        ["(host given at run time)", "shell.example"]
    );
    assert!(
        got.findings
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::DownloadsAndRuns && item.line == 9)
    );
    assert_eq!(got.embedded.len(), 2);
    assert!(
        got.embedded
            .iter()
            .all(|item| item.language == Language::Shell && item.file == "src/main.ts")
    );
}

#[test]
fn reads_js_in_shell_with_original_line_numbers() {
    let got = read_shell(
        "node -e 'fetch(\"https://eval.example\")'\nnode - <<'JS'\nprocess.env.IN_HEREDOC\nJS\n",
        "hooks/run",
        8,
        &mut Budget::default(),
    );
    assert_eq!(names(&got.findings.hosts), ["eval.example"]);
    assert_eq!(names(&got.findings.env), ["IN_HEREDOC"]);
    assert_eq!(got.findings.hosts[0].line, 8);
    assert_eq!(got.findings.env[0].line, 10);
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn reads_literal_process_options_and_net_destinations() {
    let got = js(r#"const cp = require('child_process')
cp.spawn('curl https://spawn.example', {shell: true})
new Deno.Command('node', {args: ['./deno.cts']}).spawn()
Bun.spawn({cmd: ['node', './bun.cjs']})
const net = require('node:net')
net.connect(443, 'socket.example')
net.connect({port: 443, host: 'options.example'})
const xhr = new XMLHttpRequest()
xhr.open('GET', 'https://xhr.example')"#);
    assert_eq!(
        names(&got.findings.hosts),
        [
            "(host given at run time)",
            "options.example",
            "socket.example",
            "spawn.example",
            "xhr.example"
        ]
    );
    assert_eq!(names(&got.findings.programs), ["curl", "node", "node"]);
    assert_eq!(
        got.edges
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["bun.cjs", "deno.cts"]
    );
    assert!(got.findings.unfollowed.is_empty());
}

#[test]
fn keeps_code_inside_destructured_defaults_and_comma_declarations_visible() {
    let got = js(r#"const a = require('fs'), b = require('https');
const {NAME = fetch('https://default.example')} = process.env;
b.get('https://alias.example');
a.writeFileSync('note', 'text');
process.env?.['OPTIONAL'];
obj?.[computed]?.();"#)
    .findings;
    assert_eq!(names(&got.hosts), ["alias.example", "default.example"]);
    assert_eq!(names(&got.writes), ["note"]);
    assert_eq!(names(&got.env), ["NAME", "OPTIONAL"]);
    assert_eq!(got.unfollowed.len(), 1);
    assert_eq!(got.unfollowed[0].reason, Reason::ComputedAccess);
}

#[test]
fn reads_js_and_ts_extensions_and_first_line_shebangs() {
    use knacksack_index::{
        checksum::{Entry, EntryKind},
        code::read_part,
        executable::{EntryFiles, executable_parts},
    };
    let entries = [
        (
            ".mcp.json",
            r#"{"server":{"command":"sh","args":["-c","./entry.js; ./entry.mjs; ./entry.cjs; ./entry.ts; ./entry.mts; ./entry.cts; ./bin/node; ./bin/bun; ./bin/deno"]}}"#,
        ),
        ("entry.js", "fetch('https://js.example')"),
        ("entry.mjs", "fetch('https://mjs.example')"),
        ("entry.cjs", "fetch('https://cjs.example')"),
        ("entry.ts", "fetch('https://ts.example')"),
        ("entry.mts", "fetch('https://mts.example')"),
        ("entry.cts", "fetch('https://cts.example')"),
        (
            "bin/node",
            "#!/usr/bin/env -S node --some-flag\nfetch('https://node.example')",
        ),
        ("bin/bun", "#!/usr/bin/bun\nfetch('https://bun.example')"),
        (
            "bin/deno",
            "#!/usr/bin/env deno run\nfetch('https://deno.example')",
        ),
    ]
    .into_iter()
    .map(|(path, source)| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: source.as_bytes().to_vec(),
    })
    .collect::<Vec<_>>();
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let got = read_part(&entries, &parts, &parts.parts[0]);
    assert_eq!(
        names(&got.hosts),
        [
            "bun.example",
            "cjs.example",
            "cts.example",
            "deno.example",
            "js.example",
            "mjs.example",
            "mts.example",
            "node.example",
            "ts.example"
        ]
    );
    assert!(got.files.skipped.is_empty());
    assert_eq!(got.files.read.len(), 9);
}
