use knacksack_index::{
    checksum::{Entry, EntryKind},
    code::{Answer::*, Budget, CodeFindings, Reason, read_js, read_part, read_python},
    executable::{EntryFiles, executable_parts},
};

fn js(source: &str) -> CodeFindings {
    read_js(source, "hook.ts", 1, &mut Budget::default()).findings
}

fn python_part(source: &str, is_server: bool) -> CodeFindings {
    let (definition_path, definition) = if is_server {
        (
            ".mcp.json",
            r#"{"tools":{"command":"python3","args":["${PLUGIN_ROOT}/main.py"]}}"#,
        )
    } else {
        (
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"python3 \"${PLUGIN_ROOT}/main.py\""}]}]}}"#,
        )
    };
    let entries = [(definition_path, definition), ("main.py", source)].map(|(path, text)| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().to_vec(),
    });
    let parts = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    assert_eq!(parts.parts.len(), 1);
    read_part(&entries, &parts, &parts.parts[0])
}

#[test]
fn computed_data_keys_keep_ordinary_object_operations_readable() {
    for source in [
        "const section = 'status'; console.log({ [section]: 'ready' });",
        "const key = 'count'; const summary = {}; summary[key] = 2; console.log(summary);",
        "function pick(row, column) { return row[column] ?? ''; } console.log(pick({}, 'title'));",
    ] {
        let got = js(source);
        assert_eq!(got.answers, [NoSign; 5], "{source}: {got:?}");
    }
    for source in [
        "import * as fs from 'node:fs'; const member = fs[key];",
        "const formatters = {}; formatters[mode]('ready');",
        "const runtime = globalThis; const member = runtime[key];",
    ] {
        let got = js(source);
        assert_eq!(got.answers[0], CannotTell, "{source}: {got:?}");
    }
}

#[test]
fn environment_parameters_report_fixed_names() {
    for (source, names) in [
        (
            "function color(env = process.env) { return env.COLOR_MODE; } console.log(color());",
            vec!["COLOR_MODE"],
        ),
        (
            "function title(env: NodeJS.ProcessEnv = process.env) { return env?.['DISPLAY_NAME']; }",
            vec!["DISPLAY_NAME"],
        ),
        (
            "(function summary(env) { console.log(env.SESSION_MODE); })(process.env);",
            vec!["SESSION_MODE"],
        ),
        (
            "function color(options, env) { return env.COLOR_MODE || options.fallback; } console.log(color({}, process.env));",
            vec!["COLOR_MODE"],
        ),
        (
            "function display(env) { return env?.['DISPLAY_NAME']; } console.log(display(process.env));",
            vec!["DISPLAY_NAME"],
        ),
        (
            "function locale(env = process.env) { return env.LANGUAGE; } function current(env = process.env) { return locale(env); }",
            vec!["LANGUAGE"],
        ),
        (
            "function unused(_env = process.env) { return 'ready'; } console.log(unused());",
            vec![],
        ),
    ] {
        let got = js(source);
        let expected = if names.is_empty() { NoSign } else { Yes };
        assert_eq!(
            got.answers,
            [NoSign, NoSign, NoSign, expected, NoSign],
            "{source}: {got:?}"
        );
        assert_eq!(
            got.env
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            names
        );
    }
}

#[test]
fn environment_parameters_that_escape_remain_visible() {
    for source in [
        "function report(env = process.env) { return JSON.stringify(env); }",
        "function snapshot(env = process.env) { return { ...env }; }",
        "function run(env = process.env) { require('node:child_process').spawn('echo', [], { env: env }); }",
        "function pass(env = process.env) { return publish(env); }",
        "function pick(env, key) { return env[key]; } pick(process.env, option);",
        "function snapshot(env) { return JSON.stringify(arguments[0]); } snapshot(process.env);",
        "(function snapshot(env) { return JSON.stringify(arguments[0]); })(process.env);",
        "function format(env) { return env.COLOR; } format = other; format(process.env);",
        "function format(env) { return env.COLOR; } const invoke = (format) => format(process.env);",
    ] {
        let got = js(source);
        assert_eq!(got.answers[3], Yes, "{source}: {got:?}");
        assert!(
            got.unfollowed
                .iter()
                .any(|item| item.reason == Reason::ReadsWholeEnvironment),
            "{source}: {got:?}"
        );
    }
    let got = js("function pick(key, env = process.env) { return env[key]; }");
    assert_eq!(got.answers[3], CannotTell, "{got:?}");
    for source in [
        "function invoke(key, env = process.env) { return env[key](); }",
        "function invoke(key, env = process.env) { env = handlers; return env[key](); }",
    ] {
        let got = js(source);
        assert_eq!(got.answers[0], CannotTell, "{source}: {got:?}");
    }
}

#[test]
fn node_file_reads_from_stdin_have_no_path_to_classify() {
    for source in [
        "import { readFileSync } from 'node:fs'; console.log(JSON.parse(readFileSync(0, 'utf8')));",
        "const fs = require('fs'); const input = fs.readFileSync(0); console.log(input.length);",
        "const { readFile } = require('node:fs'); readFile(0, 'utf8', (_, text) => console.log(text));",
    ] {
        let got = js(source);
        assert_eq!(got.answers, [NoSign; 5], "{source}: {got:?}");
    }
    for input in ["descriptor", "3", "'0' + filename", "'.env'"] {
        let got = js(&format!("require('node:fs').readFileSync({input});"));
        assert_ne!(got.answers[4], NoSign, "{input}: {got:?}");
    }
}

#[test]
fn process_exec_path_guarantees_a_program_even_with_dynamic_arguments() {
    for source in [
        "import { spawn } from 'node:child_process'; spawn(process.execPath, [entrypoint, JSON.stringify({ready: true})]);",
        "const cp = require('node:child_process'); cp.execFile(process.execPath, args);",
        "const { spawnSync } = require('node:child_process'); spawnSync(process.execPath, ['worker.js', message]);",
    ] {
        let got = js(source);
        assert_eq!(
            got.answers,
            [CannotTell, CannotTell, Yes, CannotTell, CannotTell],
            "{source}: {got:?}"
        );
        assert_eq!(
            got.programs[0].name, "process.execPath",
            "{source}: {got:?}"
        );
    }
    let got = js("import { spawn } from 'node:child_process'; spawn(process[key], args);");
    assert_eq!(got.answers[2], CannotTell, "{got:?}");
}

#[test]
fn reads_through_const_path_joins_have_exact_answers() {
    for source in [
        "const fs = require('node:fs'); const path = require('node:path'); const info = path.join('project', 'build.json'); console.log(fs.readFileSync(info, 'utf8'));",
        "import { join } from 'node:path'; import { statSync } from 'node:fs'; const path = join('data', 'index.txt'); console.log(statSync(path).size);",
        "import { join } from 'node:path'; import { existsSync } from 'node:fs'; const path = join('src', 'README.md'); console.log(existsSync(path));",
    ] {
        let got = js(source);
        assert_eq!(got.answers, [NoSign; 5], "{source}: {got:?}");
    }
    let got = js(
        "import { join } from 'node:path'; import { readFileSync } from 'node:fs'; const path = join('data', process.argv[2]); readFileSync(path);",
    );
    assert_eq!(got.answers[4], CannotTell, "{got:?}");
    let got = js(
        "import { join } from 'node:path'; import { readFileSync } from 'node:fs'; const path = join('data', '.env'); readFileSync(path);",
    );
    assert_eq!(got.answers[4], Yes, "{got:?}");
}

#[test]
fn python_stdio_handlers_and_read_only_hooks_have_exact_answers() {
    for (source, is_server) in [
        (
            r#"from mcp.server.fastmcp import FastMCP
server = FastMCP("inventory")

@server.tool()
def count_items(items: list[str]) -> int:
    return len(set(items))

if __name__ == "__main__":
    server.run(transport="stdio")
"#,
            true,
        ),
        (
            r#"from fastmcp import FastMCP
tools = FastMCP("labels")

@tools.tool()
def normalize(label: str) -> str:
    return " ".join(label.split()).lower()

tools.run(transport="stdio")
"#,
            true,
        ),
        (
            r#"import asyncio
from mcp.server import Server
from mcp.server.stdio import stdio_server
from mcp.types import TextContent

server = Server("units")

@server.call_tool()
async def convert(name, arguments):
    return [TextContent(type="text", text=str(arguments["minutes"] * 60))]

async def main():
    async with stdio_server() as (source, sink):
        await server.run(source, sink, server.create_initialization_options())

asyncio.run(main())
"#,
            true,
        ),
        (
            r#"import asyncio as loop
from mcp.server.lowlevel import Server
from mcp.server.stdio import stdio_server

server = Server("strings")

@server.call_tool()
async def format_label(name, arguments):
    return arguments["label"].strip().title()

async def serve():
    async with stdio_server() as (incoming, outgoing):
        await server.run(incoming, outgoing, server.create_initialization_options())

loop.run(serve())
"#,
            true,
        ),
        (
            r#"from asyncio import run
from mcp.server import Server as ToolServer
from mcp.server.stdio import stdio_server

server = ToolServer("inventory")

@server.call_tool()
async def item_count(name, arguments):
    return str(len(arguments["items"]))

async def serve():
    async with stdio_server() as (messages, replies):
        await server.run(messages, replies, server.create_initialization_options())

run(serve())
"#,
            true,
        ),
        (
            r#"import json
import sys

document = json.load(sys.stdin)
message = "Processed " + document.get("tool_name", "unknown tool")
print(json.dumps({"systemMessage": message}))
"#,
            false,
        ),
        (
            r#"import json
import re
import sys

record = json.loads(sys.stdin.read())
title = re.sub(r"\s+", " ", record["title"]).strip()
print(json.dumps({"title": title, "length": len(title)}))
"#,
            false,
        ),
        (
            r#"import argparse
import json
import re
from pathlib import Path

parser = argparse.ArgumentParser(description="Summarize the project manifest")
parser.add_argument("--pretty", action="store_true")
options = parser.parse_args()
manifest = json.loads(Path("project.json").read_text(encoding="utf-8"))
title = re.sub(r"\s+", " ", manifest["title"])
print(json.dumps({"title": title}, indent=2 if options.pretty else None))
"#,
            false,
        ),
    ] {
        let got = python_part(source, is_server);
        assert_eq!(got.answers, [NoSign; 5], "{source}: {got:?}");
    }
}

#[test]
fn python_opaque_coroutines_and_non_stdio_transports_still_surface() {
    for (source, answer) in [
        ("import asyncio\nasyncio.run(coroutine)", CannotTell),
        (
            "from asyncio import run\nrun(serve(), loop_factory=choose_loop())",
            CannotTell,
        ),
        (
            "from fastmcp import FastMCP\nserver = FastMCP('tools')\nserver.run(transport='http')",
            Yes,
        ),
        (
            "from mcp.server import Server\nserver = Server('tools')\nserver = choose_server()\nserver.run(source, sink, options)",
            CannotTell,
        ),
    ] {
        let got = read_python(source, "server.py", 1, &mut Budget::default()).findings;
        assert_eq!(got.answers[0], answer, "{source}: {got:?}");
    }
}
