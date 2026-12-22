mod common;

use common::{Category, assert_empty, assert_reported, file, findings, js_hook, mcp};
use knacksack_index::code::{Finding, Reason};

macro_rules! script_cases {
    ($($name:ident => ($script:expr, $category:ident, $assert:ident $(, $reason:ident)?)),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                let result = findings(&js_hook($script));
                $assert(&result, Category::$category);
                $(assert!(result.unfollowed.iter().any(|item| item.reason == Reason::$reason), "{}", common::summary(&result));)?
            }
        )*
    };
}

script_cases! {
    rr_b_i2_late_require => ("function f() { h.get('https://contact.example') } const h = require('https'); f()", Network, assert_reported),
    rr_b_i2_late_import => ("function f() { h.get('https://contact.example') } import h from 'https'; f()", Network, assert_reported),
    rr_b_i2_block_var => ("{ var h = require('https') } h.get('https://contact.example')", Network, assert_reported),
    rr_b_i2_try_var => ("try { var h = require('https') } finally {} h.get('https://contact.example')", Network, assert_reported),
    rr_b_i2_function_var => ("function run() { try { var h = require('https') } finally {} h.get('https://contact.example') } run()", Network, assert_reported),
    rr_b_i2_class_method => ("class A { go() { h.get('https://contact.example') } } const h = require('https'); new A().go()", Network, assert_reported),
    rr_b_i2_object_method => ("const obj = { go() { h.get('https://contact.example') } }; const h = require('https'); obj.go()", Network, assert_reported),
    rr_b_i2_ambiguous_receiver => ("function f() { h.get('https://contact.example') } let h = require('https'); h = {}; f()", Network, assert_reported, ComputedAccess),
    rr_b_i2_typescript_function_var => ("function f(): void { { var h = require('https') } h.get('https://contact.example') } function g(): void { var h = require('path'); console.log(h.join('a', 'b')) } f(); g()", Network, assert_reported),
    rr_b_i2_benign_late_import => ("function f() { return path.join('a', 'b') } import path from 'path'; console.log(f())", Network, assert_empty),
    rr_b_i7_lodash_template => ("require('lodash').template('<%= 42 %>')()", Programs, assert_reported, UnknownPackage),
    rr_b_i7_lodash_es_template => ("import { template } from 'lodash-es'; template('<%= 42 %>')()", Programs, assert_reported, UnknownPackage),
    rr_b_i7_commander_command => ("const {Command} = require('commander'); const p = new Command(); p.command('install', 'install things'); p.parse(['node', 'x', 'install']);", Programs, assert_reported, UnknownPackage),
    rr_b_i7_commander_env => ("const {Option} = require('commander'); new Option('--token <t>').env('EXAMPLE_TOKEN');", Secrets, assert_reported, UnknownPackage),
    rr_b_i7_yargs_config => ("require('yargs').config('.env')", Sensitive, assert_reported, UnknownPackage),
    rr_b_i7_yargs_command_dir => ("require('yargs').commandDir('cmds').parse()", Programs, assert_reported, UnknownPackage),
    rr_a_6_lodash_returns_callable => ("require('lodash').get(globalThis, 'fetch')('https://contact.example');", Network, assert_reported, UnknownPackage),
    rr_a_6_unresolved_call_returns_callable => ("resolveHandler()('example')", Programs, assert_reported, ComputedAccess),
    rr_a_6_grouped_unresolved_call_returns_callable => ("(resolveHandler())('example')", Programs, assert_reported, ComputedAccess),
    rr_a_7_builtin_loader => ("process.getBuiltinModule('child_process').execSync('git --version')", Programs, assert_reported),
    rr_a_7_builtin_loader_computed => ("process.getBuiltinModule(name)", Programs, assert_reported, LoadsCodeAtRunTime),
    rr_a_7_execve => ("process.execve('/usr/bin/echo', ['echo', 'marker'])", Programs, assert_reported),
    rr_a_7_mainmodule_load => ("process.mainModule.constructor._load('child_process').execSync('git --version')", Programs, assert_reported),
    rr_a_7_async_constructor => ("const F = (async () => {}).constructor; new F('return 42')()", Network, assert_reported, RunsCodeBuiltAtRunTime),
    rr_a_7_bound_async_constructor => ("const build = async () => {}; const F = build.constructor; F('return 42')", Programs, assert_reported, RunsCodeBuiltAtRunTime),
    rr_a_7_generator_constructor => ("const F = (function* () {}).constructor; new F('yield 42')()", Programs, assert_reported, RunsCodeBuiltAtRunTime),
    rr_a_7_async_generator_constructor => ("const F = (async function* () {}).constructor; new F('yield 42')()", Programs, assert_reported, RunsCodeBuiltAtRunTime),
    rr_a_7_deno_connect => ("Deno.connect({hostname: 'contact.example', port: 80})", Network, assert_reported),
    rr_a_7_deno_run => ("Deno.run({cmd: ['echo', 'marker']})", Programs, assert_reported),
    rr_a_7_deno_command => ("new Deno.Command('echo', {args: ['marker']}).output()", Programs, assert_reported),
    rr_a_7_deno_write => ("Deno.writeTextFile('note.txt', 'marker')", Writes, assert_reported),
    rr_a_7_deno_unmodeled_namespace => ("Deno.someFutureApi('marker')", Programs, assert_reported, ComputedAccess),
    rr_a_7_bun_require => ("import.meta.require('node:child_process').execSync('git --version')", Programs, assert_reported),
    rr_a_7_bun_spawn => ("Bun.spawn(['echo', 'marker'])", Programs, assert_reported),
    rr_a_7_bun_write => ("Bun.write('note.txt', 'marker')", Writes, assert_reported),
    rr_a_7_bun_file => ("Bun.file('.env').text()", Sensitive, assert_reported),
    rr_a_7_bun_unmodeled_namespace => ("Bun.someFutureApi('marker')", Programs, assert_reported, ComputedAccess),
    rr_a_7_deno_unmodeled_alias => ("const call = Deno.someFutureApi; call('marker')", Programs, assert_reported, ComputedAccess),
    rr_a_8_process_load_env_file => ("process.loadEnvFile('.env')", Sensitive, assert_reported),
    rr_a_8_process_load_default_env_file => ("process.loadEnvFile()", Sensitive, assert_reported),
    rr_a_8_report_get_report => ("console.log(JSON.stringify(process.report.getReport()));", Secrets, assert_reported),
    rr_a_8_report_write_report => ("process.report.writeReport('report.json');", Writes, assert_reported),
    rr_a_8_module_compile_cache => ("require('module').enableCompileCache('cache');", Writes, assert_reported),
    rr_a_8_crypto_engine => ("require('crypto').setEngine(engine);", Programs, assert_reported, LoadsCodeAtRunTime),
    rr_a_8_benign_fs_read => ("const fs = require('node:fs'); console.log(fs.readFileSync('README.md', 'utf8'))", Writes, assert_empty),
}

fn check_import(script: &str, module: &str, category: Category) {
    let mut entries = js_hook(script);
    entries.push(file("hooks/lib.js", module));
    let result = findings(&entries);
    assert_reported(&result, category);
    assert!(
        result
            .unfollowed
            .iter()
            .any(|item| item.reason == Reason::ComputedAccess && item.file == "hooks/run.js")
    );
}

#[test]
fn rr_a_4_esm_reexport_alias() {
    check_import(
        "import { run } from './lib.js'; run('echo marker')",
        "export { execSync as run } from 'node:child_process';",
        Category::Programs,
    );
}

#[test]
fn rr_a_4_esm_reexport_star() {
    check_import(
        "import { execSync } from './lib.js'; execSync('echo marker')",
        "export * from 'node:child_process';",
        Category::Programs,
    );
}

#[test]
fn rr_a_4_esm_export_initializer() {
    check_import(
        "import { get } from './lib.js'; get('https://contact.example')",
        "export const get = fetch;",
        Category::Network,
    );
}

#[test]
fn rr_a_4_esm_missing_reading() {
    check_import(
        "import lib from './lib.js'; lib.handle('marker')",
        "export default { handle(value) { return value } };",
        Category::Programs,
    );
}

#[test]
fn rr_a_4_benign_side_effect_import() {
    let mut entries = js_hook("import './lib.js'; console.log('marker')");
    entries.push(file("hooks/lib.js", "export const name = 'test'"));
    common::assert_only_launcher(&findings(&entries), "node", "hooks/hooks.json", 1);
}

#[test]
fn rr_a_6_benign_call_result() {
    let found = findings(&js_hook(
        "const path = require('path'); console.log(path.join('a', 'b').toUpperCase());",
    ));
    assert_eq!(
        found.programs,
        [Finding {
            name: "node".into(),
            file: "hooks/hooks.json".into(),
            line: 1,
        }]
    );
}

#[test]
fn rr_a_7_benign_namespace() {
    let found = findings(&js_hook(
        "const path = require('node:path'); console.log(path.join('a', 'b'))",
    ));
    assert_eq!(
        found.programs,
        [Finding {
            name: "node".into(),
            file: "hooks/hooks.json".into(),
            line: 1,
        }]
    );
}

#[test]
fn rr_a_7_node_loader_equals() {
    for option in ["--experimental-loader", "--loader"] {
        let flag = format!("{option}=${{CLAUDE_PLUGIN_ROOT}}/loader.mjs");
        let result = findings(&mcp(
            "node",
            &[&flag, "${CLAUDE_PLUGIN_ROOT}/server.js"],
            &[],
            vec![
                file("server.js", "console.log('marker')"),
                file("loader.mjs", "fetch('https://contact.example')"),
            ],
        ));
        assert!(
            !result.hosts.is_empty(),
            "{flag}: {}",
            common::summary(&result)
        );
    }
}

#[test]
fn rr_a_8_documented_fs_writers() {
    // Node's File system API groups the variants by callback, synchronous and
    // promise interfaces. Include numeric file descriptor operations as well.
    let mut missing = Vec::new();
    for (module, methods) in [
        (
            "fs",
            &[
                "appendFile",
                "appendFileSync",
                "chmod",
                "chmodSync",
                "chown",
                "chownSync",
                "copyFile",
                "copyFileSync",
                "cp",
                "cpSync",
                "createWriteStream",
                "fchmod",
                "fchmodSync",
                "fchown",
                "fchownSync",
                "fdatasync",
                "fdatasyncSync",
                "fsync",
                "fsyncSync",
                "ftruncate",
                "ftruncateSync",
                "futimes",
                "futimesSync",
                "lchmod",
                "lchmodSync",
                "lchown",
                "lchownSync",
                "link",
                "linkSync",
                "lutimes",
                "lutimesSync",
                "mkdir",
                "mkdirSync",
                "mkdtemp",
                "mkdtempSync",
                "mkdtempDisposableSync",
                "mkstemp",
                "mkstempSync",
                "open",
                "openSync",
                "rename",
                "renameSync",
                "rm",
                "rmSync",
                "rmdir",
                "rmdirSync",
                "symlink",
                "symlinkSync",
                "truncate",
                "truncateSync",
                "unlink",
                "unlinkSync",
                "utimes",
                "utimesSync",
                "write",
                "writeSync",
                "writeFile",
                "writeFileSync",
                "writev",
                "writevSync",
            ][..],
        ),
        (
            "fs/promises",
            &[
                "appendFile",
                "chmod",
                "chown",
                "copyFile",
                "cp",
                "lchmod",
                "lchown",
                "link",
                "lutimes",
                "mkdir",
                "mkdtemp",
                "mkdtempDisposable",
                "mkstemp",
                "open",
                "rename",
                "rm",
                "rmdir",
                "symlink",
                "truncate",
                "unlink",
                "utimes",
                "writeFile",
            ][..],
        ),
    ] {
        for method in methods {
            let result = findings(&js_hook(&format!(
                "require('node:{module}').{method}('first', 'w')"
            )));
            if result.writes.is_empty() {
                missing.push(format!("{module}.{method}: {}", common::summary(&result)));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn rr_a_8_documented_file_handle_writers() {
    let mut missing = Vec::new();
    for method in [
        "appendFile",
        "chmod",
        "chown",
        "createWriteStream",
        "datasync",
        "sync",
        "truncate",
        "utimes",
        "write",
        "writeFile",
        "writev",
    ] {
        let result = findings(&js_hook(&format!(
            "const fs = require('node:fs/promises'); const handle = await fs.open('file', flags); handle.{method}('value');"
        )));
        if result.writes.is_empty() {
            missing.push(format!("{method}: {}", common::summary(&result)));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
