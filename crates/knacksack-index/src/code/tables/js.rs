#[derive(Clone, Copy)]
pub(super) enum Action {
    Shell,
    Process,
    Fork,
    Url,
    Host,
    Socket,
    XhrOpen,
    Listen,
    Network,
    Write,
    Move,
    Copy,
    Open,
    Read,
    Eval,
    Timer,
    Env,
}

use Action::*;

type Row = (&'static str, &'static str, Action);

macro_rules! call_rows {
    ($($test:ident => ($module:literal, $name:literal, $action:ident)),* $(,)?) => {
        const ROWS: &[Row] = &[$(($module, $name, $action)),*];

        $(
            #[cfg(test)]
            #[test]
            fn $test() {
                tests::check(($module, $name, $action));
            }
        )*
    };
}

call_rows! {
    global_event_source => ("", "EventSource", Url),
    global_function => ("", "Function", Eval),
    global_web_socket => ("", "WebSocket", Url),
    global_xmlhttp_request => ("", "XMLHttpRequest", Url),
    global_eval => ("", "eval", Eval),
    global_fetch => ("", "fetch", Url),
    global_set_interval => ("", "setInterval", Timer),
    global_set_timeout => ("", "setTimeout", Timer),
    runtime_bun_file => ("@bun", "file", Read),
    runtime_bun_spawn => ("@bun", "spawn", Process),
    runtime_bun_spawn_sync => ("@bun", "spawnSync", Process),
    runtime_bun_write => ("@bun", "write", Write),
    runtime_deno_command => ("@deno", "Command", Process),
    runtime_deno_mkdir => ("@deno", "mkdir", Write),
    runtime_deno_mkdir_sync => ("@deno", "mkdirSync", Write),
    runtime_deno_read_dir => ("@deno", "readDir", Read),
    runtime_deno_read_dir_sync => ("@deno", "readDirSync", Read),
    runtime_deno_read_file => ("@deno", "readFile", Read),
    runtime_deno_read_file_sync => ("@deno", "readFileSync", Read),
    runtime_deno_read_text_file => ("@deno", "readTextFile", Read),
    runtime_deno_read_text_file_sync => ("@deno", "readTextFileSync", Read),
    runtime_deno_remove => ("@deno", "remove", Write),
    runtime_deno_remove_sync => ("@deno", "removeSync", Write),
    runtime_deno_write_file => ("@deno", "writeFile", Write),
    runtime_deno_write_file_sync => ("@deno", "writeFileSync", Write),
    runtime_deno_write_text_file => ("@deno", "writeTextFile", Write),
    runtime_deno_write_text_file_sync => ("@deno", "writeTextFileSync", Write),
    runtime_deno_env_get => ("@deno.env", "get", Env),
    runtime_xhr_open => ("@xhr", "open", XhrOpen),
    axios_call => ("axios", "", Url),
    axios_delete => ("axios", "delete", Url),
    axios_get => ("axios", "get", Url),
    axios_head => ("axios", "head", Url),
    axios_options => ("axios", "options", Url),
    axios_patch => ("axios", "patch", Url),
    axios_post => ("axios", "post", Url),
    axios_put => ("axios", "put", Url),
    axios_request => ("axios", "request", Url),
    child_process_exec => ("child_process", "exec", Shell),
    child_process_exec_file => ("child_process", "execFile", Process),
    child_process_exec_file_sync => ("child_process", "execFileSync", Process),
    child_process_exec_sync => ("child_process", "execSync", Shell),
    child_process_fork => ("child_process", "fork", Fork),
    child_process_spawn => ("child_process", "spawn", Process),
    child_process_spawn_sync => ("child_process", "spawnSync", Process),
    dgram_create_socket => ("dgram", "createSocket", Network),
    dns_lookup => ("dns", "lookup", Host),
    dns_lookup_service => ("dns", "lookupService", Host),
    dns_resolve => ("dns", "resolve", Host),
    dns_resolve4 => ("dns", "resolve4", Host),
    dns_resolve6 => ("dns", "resolve6", Host),
    dns_resolve_any => ("dns", "resolveAny", Host),
    dns_resolve_caa => ("dns", "resolveCaa", Host),
    dns_resolve_cname => ("dns", "resolveCname", Host),
    dns_resolve_mx => ("dns", "resolveMx", Host),
    dns_resolve_naptr => ("dns", "resolveNaptr", Host),
    dns_resolve_ns => ("dns", "resolveNs", Host),
    dns_resolve_ptr => ("dns", "resolvePtr", Host),
    dns_resolve_soa => ("dns", "resolveSoa", Host),
    dns_resolve_srv => ("dns", "resolveSrv", Host),
    dns_resolve_txt => ("dns", "resolveTxt", Host),
    dns_reverse => ("dns", "reverse", Host),
    dns_promises_lookup => ("dns/promises", "lookup", Host),
    dns_promises_lookup_service => ("dns/promises", "lookupService", Host),
    dns_promises_resolve => ("dns/promises", "resolve", Host),
    dns_promises_resolve4 => ("dns/promises", "resolve4", Host),
    dns_promises_resolve6 => ("dns/promises", "resolve6", Host),
    dns_promises_resolve_any => ("dns/promises", "resolveAny", Host),
    dns_promises_resolve_caa => ("dns/promises", "resolveCaa", Host),
    dns_promises_resolve_cname => ("dns/promises", "resolveCname", Host),
    dns_promises_resolve_mx => ("dns/promises", "resolveMx", Host),
    dns_promises_resolve_naptr => ("dns/promises", "resolveNaptr", Host),
    dns_promises_resolve_ns => ("dns/promises", "resolveNs", Host),
    dns_promises_resolve_ptr => ("dns/promises", "resolvePtr", Host),
    dns_promises_resolve_soa => ("dns/promises", "resolveSoa", Host),
    dns_promises_resolve_srv => ("dns/promises", "resolveSrv", Host),
    dns_promises_resolve_txt => ("dns/promises", "resolveTxt", Host),
    dns_promises_reverse => ("dns/promises", "reverse", Host),
    execa_call => ("execa", "", Process),
    execa_execa => ("execa", "execa", Process),
    execa_execa_command => ("execa", "execaCommand", Shell),
    execa_execa_command_sync => ("execa", "execaCommandSync", Shell),
    execa_execa_sync => ("execa", "execaSync", Process),
    fs_access => ("fs", "access", Read),
    fs_access_sync => ("fs", "accessSync", Read),
    fs_append_file => ("fs", "appendFile", Write),
    fs_append_file_sync => ("fs", "appendFileSync", Write),
    fs_chmod => ("fs", "chmod", Write),
    fs_chmod_sync => ("fs", "chmodSync", Write),
    fs_chown => ("fs", "chown", Write),
    fs_chown_sync => ("fs", "chownSync", Write),
    fs_copy_file => ("fs", "copyFile", Copy),
    fs_copy_file_sync => ("fs", "copyFileSync", Copy),
    fs_cp => ("fs", "cp", Copy),
    fs_cp_sync => ("fs", "cpSync", Copy),
    fs_create_read_stream => ("fs", "createReadStream", Read),
    fs_create_write_stream => ("fs", "createWriteStream", Write),
    fs_exists => ("fs", "exists", Read),
    fs_exists_sync => ("fs", "existsSync", Read),
    fs_link => ("fs", "link", Copy),
    fs_link_sync => ("fs", "linkSync", Copy),
    fs_lstat => ("fs", "lstat", Read),
    fs_lstat_sync => ("fs", "lstatSync", Read),
    fs_mkdir => ("fs", "mkdir", Write),
    fs_mkdir_sync => ("fs", "mkdirSync", Write),
    fs_mkdtemp => ("fs", "mkdtemp", Write),
    fs_mkdtemp_sync => ("fs", "mkdtempSync", Write),
    fs_open => ("fs", "open", Open),
    fs_open_sync => ("fs", "openSync", Open),
    fs_opendir => ("fs", "opendir", Read),
    fs_opendir_sync => ("fs", "opendirSync", Read),
    fs_read_file => ("fs", "readFile", Read),
    fs_read_file_sync => ("fs", "readFileSync", Read),
    fs_readdir => ("fs", "readdir", Read),
    fs_readdir_sync => ("fs", "readdirSync", Read),
    fs_readlink => ("fs", "readlink", Read),
    fs_readlink_sync => ("fs", "readlinkSync", Read),
    fs_realpath => ("fs", "realpath", Read),
    fs_realpath_sync => ("fs", "realpathSync", Read),
    fs_rename => ("fs", "rename", Move),
    fs_rename_sync => ("fs", "renameSync", Move),
    fs_rm => ("fs", "rm", Write),
    fs_rm_sync => ("fs", "rmSync", Write),
    fs_rmdir => ("fs", "rmdir", Write),
    fs_rmdir_sync => ("fs", "rmdirSync", Write),
    fs_stat => ("fs", "stat", Read),
    fs_stat_sync => ("fs", "statSync", Read),
    fs_symlink => ("fs", "symlink", Copy),
    fs_symlink_sync => ("fs", "symlinkSync", Copy),
    fs_truncate => ("fs", "truncate", Write),
    fs_truncate_sync => ("fs", "truncateSync", Write),
    fs_unlink => ("fs", "unlink", Write),
    fs_unlink_sync => ("fs", "unlinkSync", Write),
    fs_write_file => ("fs", "writeFile", Write),
    fs_write_file_sync => ("fs", "writeFileSync", Write),
    fs_promises_access => ("fs/promises", "access", Read),
    fs_promises_append_file => ("fs/promises", "appendFile", Write),
    fs_promises_chmod => ("fs/promises", "chmod", Write),
    fs_promises_chown => ("fs/promises", "chown", Write),
    fs_promises_copy_file => ("fs/promises", "copyFile", Copy),
    fs_promises_cp => ("fs/promises", "cp", Copy),
    fs_promises_create_read_stream => ("fs/promises", "createReadStream", Read),
    fs_promises_create_write_stream => ("fs/promises", "createWriteStream", Write),
    fs_promises_exists => ("fs/promises", "exists", Read),
    fs_promises_link => ("fs/promises", "link", Copy),
    fs_promises_lstat => ("fs/promises", "lstat", Read),
    fs_promises_mkdir => ("fs/promises", "mkdir", Write),
    fs_promises_mkdtemp => ("fs/promises", "mkdtemp", Write),
    fs_promises_open => ("fs/promises", "open", Open),
    fs_promises_opendir => ("fs/promises", "opendir", Read),
    fs_promises_read_file => ("fs/promises", "readFile", Read),
    fs_promises_readdir => ("fs/promises", "readdir", Read),
    fs_promises_readlink => ("fs/promises", "readlink", Read),
    fs_promises_realpath => ("fs/promises", "realpath", Read),
    fs_promises_rename => ("fs/promises", "rename", Move),
    fs_promises_rm => ("fs/promises", "rm", Write),
    fs_promises_rmdir => ("fs/promises", "rmdir", Write),
    fs_promises_stat => ("fs/promises", "stat", Read),
    fs_promises_symlink => ("fs/promises", "symlink", Copy),
    fs_promises_truncate => ("fs/promises", "truncate", Write),
    fs_promises_unlink => ("fs/promises", "unlink", Write),
    fs_promises_write_file => ("fs/promises", "writeFile", Write),
    got_call => ("got", "", Url),
    got_delete => ("got", "delete", Url),
    got_get => ("got", "get", Url),
    got_head => ("got", "head", Url),
    got_options => ("got", "options", Url),
    got_patch => ("got", "patch", Url),
    got_post => ("got", "post", Url),
    got_put => ("got", "put", Url),
    got_request => ("got", "request", Url),
    http_create_server => ("http", "createServer", Listen),
    http_get => ("http", "get", Url),
    http_request => ("http", "request", Url),
    http2_connect => ("http2", "connect", Url),
    http2_create_secure_server => ("http2", "createSecureServer", Listen),
    http2_create_server => ("http2", "createServer", Listen),
    https_create_server => ("https", "createServer", Listen),
    https_get => ("https", "get", Url),
    https_request => ("https", "request", Url),
    net_connect => ("net", "connect", Socket),
    net_create_connection => ("net", "createConnection", Socket),
    net_create_server => ("net", "createServer", Listen),
    node_fetch_call => ("node-fetch", "", Url),
    node_fetch_default => ("node-fetch", "default", Url),
    shelljs_exec => ("shelljs", "exec", Shell),
    tls_connect => ("tls", "connect", Socket),
    tls_create_server => ("tls", "createServer", Listen),
    undici_web_socket => ("undici", "WebSocket", Url),
    undici_connect => ("undici", "connect", Url),
    undici_fetch => ("undici", "fetch", Url),
    undici_pipeline => ("undici", "pipeline", Url),
    undici_request => ("undici", "request", Url),
    undici_stream => ("undici", "stream", Url),
    undici_upgrade => ("undici", "upgrade", Url),
    vm_run_in_context => ("vm", "runInContext", Eval),
    vm_run_in_new_context => ("vm", "runInNewContext", Eval),
    vm_run_in_this_context => ("vm", "runInThisContext", Eval),
    ws_call => ("ws", "", Url),
    ws_server => ("ws", "Server", Listen),
    ws_web_socket => ("ws", "WebSocket", Url),
    ws_web_socket_server => ("ws", "WebSocketServer", Listen),
}

pub(super) fn action(module: &str, name: &str) -> Option<Action> {
    let row = ROWS
        .binary_search_by(|row| (row.0, row.1).cmp(&(module, name)))
        .ok()?;
    Some(ROWS[row].2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{Budget, Reason, read_js};

    pub(super) fn check((module, name, action): Row) {
        let callee = match (module, name) {
            ("", name) => name.to_owned(),
            ("@bun", name) => format!("Bun.{name}"),
            ("@deno", name) => format!("Deno.{name}"),
            ("@deno.env", name) => format!("Deno.env.{name}"),
            ("@xhr", name) => format!("xhr.{name}"),
            (module, "") => format!("require('{module}')"),
            (module, name) => format!("require('{module}').{name}"),
        };
        let args = match action {
            Action::Shell | Action::Process => "'echo-marker'",
            Action::Fork => "'./worker.js'",
            Action::Url | Action::Host | Action::Socket => "'https://contact.example/path'",
            Action::XhrOpen => "'GET', 'https://contact.example/path'",
            Action::Listen | Action::Network => "",
            Action::Write => "'first'",
            Action::Move | Action::Copy => "'first', 'second'",
            Action::Open => "'first', 'w'",
            Action::Read => "'~/.ssh/id'",
            Action::Eval | Action::Timer => "'text'",
            Action::Env => "'TOKEN'",
        };
        let source = if matches!(action, Action::XhrOpen) {
            format!("const xhr = new XMLHttpRequest(); {callee}({args})")
        } else {
            format!("{callee}({args})")
        };
        let output = read_js(&source, "fixture.js", 7, &mut Budget::default());
        let values = &output.findings;
        let (facts, expected): (&[_], &[_]) = match action {
            Action::Shell | Action::Process => (&values.programs, &["echo-marker"]),
            Action::Fork => (&values.programs, &["node"]),
            Action::Url | Action::Host | Action::Socket => (&values.hosts, &["contact.example"]),
            Action::XhrOpen => (
                &values.hosts,
                &["(host given at run time)", "contact.example"],
            ),
            Action::Listen => (&values.hosts, &["(listens for connections)"]),
            Action::Network => (&values.hosts, &["(host given at run time)"]),
            Action::Write | Action::Open => (&values.writes, &["first"]),
            Action::Move => (&values.writes, &["first", "second"]),
            Action::Copy => (&values.writes, &["second"]),
            Action::Read => (&values.reads, &["~/.ssh/id"]),
            Action::Env => (&values.env, &["TOKEN"]),
            Action::Eval | Action::Timer => {
                assert_eq!(values.unfollowed.len(), 1, "{source}");
                let event = &values.unfollowed[0];
                assert_eq!(event.reason, Reason::RunsCodeBuiltAtRunTime, "{source}");
                assert_eq!((event.file.as_str(), event.line), ("fixture.js", 7));
                return;
            }
        };
        assert_eq!(
            facts
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{source}",
        );
        assert!(
            facts
                .iter()
                .all(|item| item.file == "fixture.js" && item.line == 7)
        );
    }

    #[test]
    fn table_is_sorted_without_duplicate_keys() {
        assert!(
            ROWS.windows(2)
                .all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1))
        );
    }
}
