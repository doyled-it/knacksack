#[derive(Clone, Copy)]
pub(super) enum Action {
    Shell,
    Worker,
    DynamicLoad,
    BuiltinLoad,
    Chdir,
    ReadGlob,
    ProgramUnknown,
    Browser,
    GitClient,
    NetworkClient,
    Git,
    GitNetwork,
    Process,
    Fork,
    Url,
    UrlSecond,
    Host,
    Socket,
    XhrOpen,
    XhrConstructor,
    Listen,
    Network,
    Write,
    WriteUnknown,
    Move,
    Copy,
    Open,
    OpenHandle,
    Read,
    Metadata,
    ReadFile,
    Eval,
    Timer,
    Env,
    WholeEnv,
    TaggedShell,
    Dotenv,
    EnvFile,
    Load,
    RequireFactory,
    SocketObject,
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
    global_async_function => ("", "AsyncFunction", Eval),
    global_async_generator_function => ("", "AsyncGeneratorFunction", Eval),
    global_event_source => ("", "EventSource", Url),
    global_function => ("", "Function", Eval),
    global_generator_function => ("", "GeneratorFunction", Eval),
    global_web_socket => ("", "WebSocket", Url),
    global_xmlhttp_request => ("", "XMLHttpRequest", XhrConstructor),
    global_eval => ("", "eval", Eval),
    global_fetch => ("", "fetch", Url),
    global_require => ("", "require", Load),
    global_set_interval => ("", "setInterval", Timer),
    global_set_timeout => ("", "setTimeout", Timer),
    anthropic_default => ("@anthropic-ai/sdk", "", NetworkClient),
    anthropic_named => ("@anthropic-ai/sdk", "Anthropic", NetworkClient),
    aws_s3_client => ("@aws-sdk/client-s3", "S3Client", NetworkClient),
    aws_sts_client => ("@aws-sdk/client-sts", "STSClient", NetworkClient),
    bun_dollar => ("@bun", "$", TaggedShell),
    runtime_bun_file => ("@bun", "file", Read),
    runtime_bun_spawn => ("@bun", "spawn", Process),
    runtime_bun_spawn_sync => ("@bun", "spawnSync", Process),
    runtime_bun_write => ("@bun", "write", Write),
    client_connect => ("@client", "connect", Network),
    client_create => ("@client", "create", Network),
    client_delete => ("@client", "delete", Network),
    client_find => ("@client", "find", Network),
    client_get => ("@client", "get", Network),
    client_graphql => ("@client", "graphql", Network),
    client_list => ("@client", "list", Network),
    client_query => ("@client", "query", Network),
    client_request => ("@client", "request", Network),
    client_retrieve => ("@client", "retrieve", Network),
    client_send => ("@client", "send", Network),
    client_set => ("@client", "set", Network),
    client_update => ("@client", "update", Network),
    runtime_deno_command => ("@deno", "Command", Process),
    runtime_deno_chdir => ("@deno", "chdir", Chdir),
    runtime_deno_chmod => ("@deno", "chmod", Write),
    runtime_deno_chmod_sync => ("@deno", "chmodSync", Write),
    runtime_deno_chown => ("@deno", "chown", Write),
    runtime_deno_chown_sync => ("@deno", "chownSync", Write),
    runtime_deno_connect => ("@deno", "connect", Socket),
    runtime_deno_connect_tls => ("@deno", "connectTls", Socket),
    runtime_deno_copy_file => ("@deno", "copyFile", Copy),
    runtime_deno_copy_file_sync => ("@deno", "copyFileSync", Copy),
    runtime_deno_link => ("@deno", "link", Copy),
    runtime_deno_link_sync => ("@deno", "linkSync", Copy),
    runtime_deno_listen => ("@deno", "listen", Listen),
    runtime_deno_listen_datagram => ("@deno", "listenDatagram", Listen),
    runtime_deno_listen_tls => ("@deno", "listenTls", Listen),
    runtime_deno_make_temp_dir => ("@deno", "makeTempDir", WriteUnknown),
    runtime_deno_make_temp_dir_sync => ("@deno", "makeTempDirSync", WriteUnknown),
    runtime_deno_make_temp_file => ("@deno", "makeTempFile", WriteUnknown),
    runtime_deno_make_temp_file_sync => ("@deno", "makeTempFileSync", WriteUnknown),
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
    runtime_deno_rename => ("@deno", "rename", Move),
    runtime_deno_rename_sync => ("@deno", "renameSync", Move),
    deno_run => ("@deno", "run", Process),
    runtime_deno_serve => ("@deno", "serve", Listen),
    runtime_deno_symlink => ("@deno", "symlink", Copy),
    runtime_deno_symlink_sync => ("@deno", "symlinkSync", Copy),
    runtime_deno_truncate => ("@deno", "truncate", Write),
    runtime_deno_truncate_sync => ("@deno", "truncateSync", Write),
    runtime_deno_utime => ("@deno", "utime", Write),
    runtime_deno_utime_sync => ("@deno", "utimeSync", Write),
    runtime_deno_write_file => ("@deno", "writeFile", Write),
    runtime_deno_write_file_sync => ("@deno", "writeFileSync", Write),
    runtime_deno_write_text_file => ("@deno", "writeTextFile", Write),
    runtime_deno_write_text_file_sync => ("@deno", "writeTextFileSync", Write),
    runtime_deno_env_get => ("@deno.env", "get", Env),
    deno_env_toobject => ("@deno.env", "toObject", WholeEnv),
    filehandle_append_file => ("@filehandle", "appendFile", WriteUnknown),
    filehandle_chmod => ("@filehandle", "chmod", WriteUnknown),
    filehandle_chown => ("@filehandle", "chown", WriteUnknown),
    filehandle_create_write_stream => ("@filehandle", "createWriteStream", WriteUnknown),
    filehandle_datasync => ("@filehandle", "datasync", WriteUnknown),
    filehandle_sync => ("@filehandle", "sync", WriteUnknown),
    filehandle_truncate => ("@filehandle", "truncate", WriteUnknown),
    filehandle_utimes => ("@filehandle", "utimes", WriteUnknown),
    filehandle_write => ("@filehandle", "write", WriteUnknown),
    filehandle_write_file => ("@filehandle", "writeFile", WriteUnknown),
    filehandle_writev => ("@filehandle", "writev", WriteUnknown),
    git_add => ("@git", "add", Git),
    git_clone => ("@git", "clone", GitNetwork),
    git_fetch => ("@git", "fetch", GitNetwork),
    git_pull => ("@git", "pull", GitNetwork),
    git_push => ("@git", "push", GitNetwork),
    git_raw => ("@git", "raw", DynamicLoad),
    git_status => ("@git", "status", Git),
    import_call => ("@import", "", Load),
    runtime_import_meta_require => ("@import", "require", Load),
    mcp_sse => ("@modelcontextprotocol/sdk/client/sse.js", "SSEClientTransport", Url),
    mcp_stdio => ("@modelcontextprotocol/sdk/client/stdio.js", "StdioClientTransport", Process),
    mcp_streamable_http => ("@modelcontextprotocol/sdk/client/streamableHttp.js", "StreamableHTTPClientTransport", Url),
    runtime_module_require => ("@module", "require", Load),
    octokit_core => ("@octokit/core", "Octokit", NetworkClient),
    octokit_rest => ("@octokit/rest", "Octokit", NetworkClient),
    process_mainmodule_require => ("@process.mainModule", "require", Load),
    process_mainmodule_constructor_load => ("@process.mainModule.constructor", "_load", Load),
    process_report_get_report => ("@process.report", "getReport", WholeEnv),
    process_report_write_report => ("@process.report", "writeReport", Write),
    socket_connect => ("@socket", "connect", Socket),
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
    cross_spawn_call => ("cross-spawn", "", Process),
    cross_spawn_sync => ("cross-spawn", "sync", Process),
    crypto_set_engine => ("crypto", "setEngine", DynamicLoad),
    del_default => ("del", "", Write),
    del_async => ("del", "deleteAsync", Write),
    del_sync => ("del", "deleteSync", Write),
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
    dotenv_config => ("dotenv", "config", Dotenv),
    execa_call => ("execa", "", Process),
    execa_execa => ("execa", "execa", Process),
    execa_execa_command => ("execa", "execaCommand", Shell),
    execa_execa_command_sync => ("execa", "execaCommandSync", Shell),
    execa_execa_sync => ("execa", "execaSync", Process),
    fs_access => ("fs", "access", Read),
    fs_access_sync => ("fs", "accessSync", Metadata),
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
    fs_exists_sync => ("fs", "existsSync", Metadata),
    fs_fchmod => ("fs", "fchmod", WriteUnknown),
    fs_fchmod_sync => ("fs", "fchmodSync", WriteUnknown),
    fs_fchown => ("fs", "fchown", WriteUnknown),
    fs_fchown_sync => ("fs", "fchownSync", WriteUnknown),
    fs_fdatasync => ("fs", "fdatasync", WriteUnknown),
    fs_fdatasync_sync => ("fs", "fdatasyncSync", WriteUnknown),
    fs_fsync => ("fs", "fsync", WriteUnknown),
    fs_fsync_sync => ("fs", "fsyncSync", WriteUnknown),
    fs_ftruncate => ("fs", "ftruncate", WriteUnknown),
    fs_ftruncate_sync => ("fs", "ftruncateSync", WriteUnknown),
    fs_futimes => ("fs", "futimes", Write),
    fs_futimes_sync => ("fs", "futimesSync", Write),
    fs_lchmod => ("fs", "lchmod", Write),
    fs_lchmod_sync => ("fs", "lchmodSync", Write),
    fs_lchown => ("fs", "lchown", Write),
    fs_lchown_sync => ("fs", "lchownSync", Write),
    fs_link => ("fs", "link", Copy),
    fs_link_sync => ("fs", "linkSync", Copy),
    fs_lstat => ("fs", "lstat", Read),
    fs_lstat_sync => ("fs", "lstatSync", Metadata),
    fs_lutimes => ("fs", "lutimes", Write),
    fs_lutimes_sync => ("fs", "lutimesSync", Write),
    fs_mkdir => ("fs", "mkdir", Write),
    fs_mkdir_sync => ("fs", "mkdirSync", Write),
    fs_mkdtemp => ("fs", "mkdtemp", Write),
    fs_mkdtemp_disposable_sync => ("fs", "mkdtempDisposableSync", Write),
    fs_mkdtemp_sync => ("fs", "mkdtempSync", Write),
    fs_mkstemp => ("fs", "mkstemp", Write),
    fs_mkstemp_sync => ("fs", "mkstempSync", Write),
    fs_open => ("fs", "open", Open),
    fs_open_sync => ("fs", "openSync", Open),
    fs_opendir => ("fs", "opendir", Read),
    fs_opendir_sync => ("fs", "opendirSync", Read),
    fs_read_file => ("fs", "readFile", ReadFile),
    fs_read_file_sync => ("fs", "readFileSync", ReadFile),
    fs_readdir => ("fs", "readdir", Read),
    fs_readdir_sync => ("fs", "readdirSync", Read),
    fs_readlink => ("fs", "readlink", Read),
    fs_readlink_sync => ("fs", "readlinkSync", Read),
    fs_realpath => ("fs", "realpath", Read),
    fs_realpath_sync => ("fs", "realpathSync", Metadata),
    fs_rename => ("fs", "rename", Move),
    fs_rename_sync => ("fs", "renameSync", Move),
    fs_rm => ("fs", "rm", Write),
    fs_rm_sync => ("fs", "rmSync", Write),
    fs_rmdir => ("fs", "rmdir", Write),
    fs_rmdir_sync => ("fs", "rmdirSync", Write),
    fs_stat => ("fs", "stat", Read),
    fs_stat_sync => ("fs", "statSync", Metadata),
    fs_symlink => ("fs", "symlink", Copy),
    fs_symlink_sync => ("fs", "symlinkSync", Copy),
    fs_truncate => ("fs", "truncate", Write),
    fs_truncate_sync => ("fs", "truncateSync", Write),
    fs_unlink => ("fs", "unlink", Write),
    fs_unlink_sync => ("fs", "unlinkSync", Write),
    fs_utimes => ("fs", "utimes", Write),
    fs_utimes_sync => ("fs", "utimesSync", Write),
    fs_write => ("fs", "write", WriteUnknown),
    fs_write_file => ("fs", "writeFile", Write),
    fs_write_file_sync => ("fs", "writeFileSync", Write),
    fs_write_sync => ("fs", "writeSync", WriteUnknown),
    fs_writev => ("fs", "writev", WriteUnknown),
    fs_writev_sync => ("fs", "writevSync", WriteUnknown),
    fs_extra_copy => ("fs-extra", "copy", Copy),
    fs_extra_copysync => ("fs-extra", "copySync", Copy),
    fs_extra_ensuredir => ("fs-extra", "ensureDir", Write),
    fs_extra_ensuredirsync => ("fs-extra", "ensureDirSync", Write),
    fs_extra_move => ("fs-extra", "move", Move),
    fs_extra_movesync => ("fs-extra", "moveSync", Move),
    fs_extra_outputfile => ("fs-extra", "outputFile", Write),
    fs_extra_outputfilesync => ("fs-extra", "outputFileSync", Write),
    fs_extra_outputjson_uppercase => ("fs-extra", "outputJSON", Write),
    fs_extra_outputjsonsync_uppercase => ("fs-extra", "outputJSONSync", Write),
    fs_extra_outputjson => ("fs-extra", "outputJson", Write),
    fs_extra_outputjsonsync => ("fs-extra", "outputJsonSync", Write),
    fs_extra_readjson_uppercase => ("fs-extra", "readJSON", Read),
    fs_extra_readjsonsync_uppercase => ("fs-extra", "readJSONSync", Read),
    fs_extra_readjson => ("fs-extra", "readJson", Read),
    fs_extra_readjsonsync => ("fs-extra", "readJsonSync", Read),
    fs_extra_remove => ("fs-extra", "remove", Write),
    fs_extra_removesync => ("fs-extra", "removeSync", Write),
    fs_extra_writejson_uppercase => ("fs-extra", "writeJSON", Write),
    fs_extra_writejsonsync_uppercase => ("fs-extra", "writeJSONSync", Write),
    fs_extra_writejson => ("fs-extra", "writeJson", Write),
    fs_extra_writejsonsync => ("fs-extra", "writeJsonSync", Write),
    fs_promises_access => ("fs/promises", "access", Read),
    fs_promises_append_file => ("fs/promises", "appendFile", Write),
    fs_promises_chmod => ("fs/promises", "chmod", Write),
    fs_promises_chown => ("fs/promises", "chown", Write),
    fs_promises_copy_file => ("fs/promises", "copyFile", Copy),
    fs_promises_cp => ("fs/promises", "cp", Copy),
    fs_promises_create_read_stream => ("fs/promises", "createReadStream", Read),
    fs_promises_create_write_stream => ("fs/promises", "createWriteStream", Write),
    fs_promises_exists => ("fs/promises", "exists", Read),
    fs_promises_lchmod => ("fs/promises", "lchmod", Write),
    fs_promises_lchown => ("fs/promises", "lchown", Write),
    fs_promises_link => ("fs/promises", "link", Copy),
    fs_promises_lstat => ("fs/promises", "lstat", Read),
    fs_promises_lutimes => ("fs/promises", "lutimes", Write),
    fs_promises_mkdir => ("fs/promises", "mkdir", Write),
    fs_promises_mkdtemp => ("fs/promises", "mkdtemp", Write),
    fs_promises_mkdtemp_disposable => ("fs/promises", "mkdtempDisposable", Write),
    fs_promises_mkstemp => ("fs/promises", "mkstemp", Write),
    fs_promises_open => ("fs/promises", "open", OpenHandle),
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
    fs_promises_utimes => ("fs/promises", "utimes", Write),
    fs_promises_write_file => ("fs/promises", "writeFile", Write),
    glob_default => ("glob", "", ReadGlob),
    glob_async => ("glob", "glob", ReadGlob),
    glob_sync => ("glob", "globSync", ReadGlob),
    glob_legacy_sync => ("glob", "sync", ReadGlob),
    got_call => ("got", "", Url),
    got_default => ("got", "default", Url),
    got_delete => ("got", "delete", Url),
    got_get => ("got", "get", Url),
    got_head => ("got", "head", Url),
    got_options => ("got", "options", Url),
    got_patch => ("got", "patch", Url),
    got_post => ("got", "post", Url),
    got_put => ("got", "put", Url),
    got_request => ("got", "request", Url),
    got_stream => ("got", "stream", Url),
    http_create_server => ("http", "createServer", Listen),
    http_get => ("http", "get", Url),
    http_request => ("http", "request", Url),
    http2_connect => ("http2", "connect", Url),
    http2_create_secure_server => ("http2", "createSecureServer", Listen),
    http2_create_server => ("http2", "createServer", Listen),
    https_create_server => ("https", "createServer", Listen),
    https_get => ("https", "get", Url),
    https_request => ("https", "request", Url),
    redis_default => ("ioredis", "", Network),
    redis_cluster => ("ioredis", "Cluster", Network),
    redis_named => ("ioredis", "Redis", Network),
    ky_call => ("ky", "", Url),
    ky_default => ("ky", "default", Url),
    ky_delete => ("ky", "delete", Url),
    ky_get => ("ky", "get", Url),
    ky_head => ("ky", "head", Url),
    ky_patch => ("ky", "patch", Url),
    ky_post => ("ky", "post", Url),
    ky_put => ("ky", "put", Url),
    module_private_load => ("module", "_load", DynamicLoad),
    module_createrequire => ("module", "createRequire", RequireFactory),
    module_enable_compile_cache => ("module", "enableCompileCache", Write),
    module_flush_compile_cache => ("module", "flushCompileCache", WriteUnknown),
    module_register => ("module", "register", DynamicLoad),
    module_register_hooks => ("module", "registerHooks", DynamicLoad),
    mongo_client => ("mongodb", "MongoClient", NetworkClient),
    mysql_connection => ("mysql2", "createConnection", Url),
    mysql_pool => ("mysql2", "createPool", Url),
    mysql_promise_connection => ("mysql2/promise", "createConnection", Url),
    mysql_promise_pool => ("mysql2/promise", "createPool", Url),
    needle_call => ("needle", "", UrlSecond),
    needle_delete => ("needle", "delete", Url),
    needle_get => ("needle", "get", Url),
    needle_head => ("needle", "head", Url),
    needle_patch => ("needle", "patch", Url),
    needle_post => ("needle", "post", Url),
    needle_put => ("needle", "put", Url),
    needle_request => ("needle", "request", UrlSecond),
    net_socket => ("net", "Socket", SocketObject),
    net_connect => ("net", "connect", Socket),
    net_create_connection => ("net", "createConnection", Socket),
    net_create_server => ("net", "createServer", Listen),
    node_fetch_call => ("node-fetch", "", Url),
    node_fetch_default => ("node-fetch", "default", Url),
    open_default => ("open", "", ProgramUnknown),
    open_app => ("open", "openApp", Process),
    openai_default => ("openai", "", NetworkClient),
    openai_named => ("openai", "OpenAI", NetworkClient),
    pg_client => ("pg", "Client", NetworkClient),
    pg_pool => ("pg", "Pool", NetworkClient),
    playwright_connect => ("playwright", "connect", Url),
    playwright_launch => ("playwright", "launch", Browser),
    process_binding => ("process", "binding", Eval),
    process_chdir => ("process", "chdir", Chdir),
    process_dlopen => ("process", "dlopen", Eval),
    process_execve => ("process", "execve", Process),
    process_get_builtin_module => ("process", "getBuiltinModule", BuiltinLoad),
    process_load_env_file => ("process", "loadEnvFile", EnvFile),
    puppeteer_connect => ("puppeteer", "connect", Url),
    puppeteer_launch => ("puppeteer", "launch", Browser),
    redis_create_client => ("redis", "createClient", NetworkClient),
    redis_create_cluster => ("redis", "createCluster", NetworkClient),
    request_call => ("request", "", Url),
    request_default => ("request", "default", Url),
    request_del => ("request", "del", Url),
    request_delete => ("request", "delete", Url),
    request_get => ("request", "get", Url),
    request_head => ("request", "head", Url),
    request_options => ("request", "options", Url),
    request_patch => ("request", "patch", Url),
    request_post => ("request", "post", Url),
    request_put => ("request", "put", Url),
    rimraf_default => ("rimraf", "", Write),
    rimraf_named => ("rimraf", "rimraf", Write),
    rimraf_sync => ("rimraf", "rimrafSync", Write),
    rimraf_sync_legacy => ("rimraf", "sync", Write),
    shelljs_cat => ("shelljs", "cat", Read),
    shelljs_exec => ("shelljs", "exec", Shell),
    shelljs_mkdir => ("shelljs", "mkdir", Write),
    shelljs_rm => ("shelljs", "rm", Write),
    shelljs_touch => ("shelljs", "touch", Write),
    simple_git_default => ("simple-git", "", GitClient),
    simple_git_named => ("simple-git", "simpleGit", GitClient),
    socket_io_client_call => ("socket.io-client", "", Url),
    socket_io_client_connect => ("socket.io-client", "connect", Url),
    socket_io_client_default => ("socket.io-client", "default", Url),
    socket_io_client_io => ("socket.io-client", "io", Url),
    sqlite_async_database => ("sqlite", "Database", Write),
    sqlite_database => ("sqlite", "DatabaseSync", Write),
    superagent_call => ("superagent", "", Url),
    superagent_del => ("superagent", "del", Url),
    superagent_delete => ("superagent", "delete", Url),
    superagent_get => ("superagent", "get", Url),
    superagent_head => ("superagent", "head", Url),
    superagent_options => ("superagent", "options", Url),
    superagent_patch => ("superagent", "patch", Url),
    superagent_post => ("superagent", "post", Url),
    superagent_put => ("superagent", "put", Url),
    tls_connect => ("tls", "connect", Socket),
    tls_create_server => ("tls", "createServer", Listen),
    undici_web_socket => ("undici", "WebSocket", Url),
    undici_connect => ("undici", "connect", Url),
    undici_fetch => ("undici", "fetch", Url),
    undici_pipeline => ("undici", "pipeline", Url),
    undici_request => ("undici", "request", Url),
    undici_stream => ("undici", "stream", Url),
    undici_upgrade => ("undici", "upgrade", Url),
    vm_script => ("vm", "Script", Eval),
    vm_compile_function => ("vm", "compileFunction", Eval),
    vm_run_in_context => ("vm", "runInContext", Eval),
    vm_run_in_new_context => ("vm", "runInNewContext", Eval),
    vm_run_in_this_context => ("vm", "runInThisContext", Eval),
    worker_create => ("worker_threads", "Worker", Worker),
    ws_call => ("ws", "", Url),
    ws_server => ("ws", "Server", Listen),
    ws_web_socket => ("ws", "WebSocket", Url),
    ws_web_socket_server => ("ws", "WebSocketServer", Listen),
    ws_default => ("ws", "default", Url),
    zx_dollar => ("zx", "$", TaggedShell),
}

pub(super) fn canonical_module(module: &str) -> &str {
    match module {
        "graceful-fs" => "fs",
        "path/posix" | "path/win32" => "path",
        module => module,
    }
}

pub(super) fn has_module(module: &str) -> bool {
    let module = canonical_module(module);
    let at = ROWS.partition_point(|row| row.0 < module);
    ROWS.get(at).is_some_and(|row| row.0 == module)
        || matches!(module, "dotenv/config" | "@aws-sdk" | "@octokit")
        || module.starts_with("@aws-sdk/")
        || module.starts_with("@octokit/")
}

pub(super) fn action(module: &str, name: &str) -> Option<Action> {
    if let Ok(index) = ROWS.binary_search_by(|row| (row.0, row.1).cmp(&(module, name))) {
        return Some(ROWS[index].2);
    }
    if (module.starts_with("@aws-sdk/client-") && name.ends_with("Client"))
        || (module.starts_with("@octokit/") && name == "Octokit")
    {
        Some(NetworkClient)
    } else {
        None
    }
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
            ("@filehandle", name) => {
                format!("(await require('node:fs/promises').open('file', flags)).{name}")
            }
            ("@process.mainModule", name) => format!("process.mainModule.{name}"),
            ("@import", "") => "import".to_owned(),
            ("@import", "require") => "import.meta.require".to_owned(),
            ("@process.mainModule.constructor", name) => {
                format!("process.mainModule.constructor.{name}")
            }
            ("@process.report", name) => format!("process.report.{name}"),
            ("@module", name) => format!("module.{name}"),
            ("@client", name) => format!("new (require('pg').Client)().{name}"),
            ("@git", name) => format!("require('simple-git')().{name}"),
            ("sqlite", name) => format!("require('node:sqlite').{name}"),
            ("@socket", name) => format!("new (require('net').Socket)().{name}"),
            ("@xhr", name) => format!("xhr.{name}"),
            ("process", name) => format!("process.{name}"),
            (module, "") => format!("require('{module}')"),
            (module, name) => format!("require('{module}').{name}"),
        };
        let args = match action {
            Action::Process if module == "@modelcontextprotocol/sdk/client/stdio.js" => {
                "{command: 'echo-marker'}"
            }
            Action::Shell | Action::Process => "'echo-marker'",
            Action::Fork | Action::Worker => "'./worker.js'",
            Action::GitNetwork => "'https://contact.example/path'",
            Action::Git
            | Action::GitClient
            | Action::ProgramUnknown
            | Action::Browser
            | Action::NetworkClient => "",
            Action::DynamicLoad => "'./local.js'",
            Action::Chdir => "'~'",
            Action::ReadGlob => "'~/.ssh/*'",
            Action::Url | Action::Host | Action::Socket => "'https://contact.example/path'",
            Action::UrlSecond => "'get', 'https://contact.example/path'",
            Action::XhrOpen => "'GET', 'https://contact.example/path'",
            Action::XhrConstructor => "",
            Action::Listen | Action::Network => "",
            Action::Write => "'first'",
            Action::WriteUnknown => "",
            Action::EnvFile => "'.env.fixture'",
            Action::BuiltinLoad => "'child_process'",
            Action::Move | Action::Copy => "'first', 'second'",
            Action::Open | Action::OpenHandle => "'first', 'w'",
            Action::Read | Action::ReadFile | Action::Metadata => "'~/.ssh/id'",
            Action::Eval | Action::Timer => "'text'",
            Action::Env => "'TOKEN'",
            Action::WholeEnv | Action::Dotenv | Action::TaggedShell | Action::SocketObject => "",
            Action::Load | Action::RequireFactory => "'./local.js'",
        };
        let source = match action {
            Action::XhrOpen => format!("const xhr = new XMLHttpRequest(); {callee}({args})"),
            Action::TaggedShell => format!("{callee}`echo-marker`"),
            Action::RequireFactory => format!("{callee}(import.meta.url)({args})"),
            Action::BuiltinLoad => format!("{callee}({args}).execSync('echo-marker')"),
            Action::GitClient => format!("{callee}().status()"),
            Action::NetworkClient => {
                let operation = match module {
                    "@anthropic-ai/sdk" => "messages.create({})",
                    "openai" => "responses.create({})",
                    "@aws-sdk/client-s3" | "@aws-sdk/client-sts" => "send(command)",
                    "@octokit/core" | "@octokit/rest" => "request('GET /user')",
                    _ => "connect()",
                };
                format!("{callee}().{operation}")
            }
            Action::Chdir => format!("{callee}({args}); require('fs').readFileSync('.ssh/id')"),
            Action::SocketObject => format!("new ({callee})().connect(80, 'contact.example')"),
            _ => format!("{callee}({args})"),
        };
        let output = read_js(&source, "fixture.js", 7, &mut Budget::default());
        let values = &output.findings;
        let (facts, expected): (&[_], &[_]) = match action {
            Action::Shell | Action::Process | Action::TaggedShell | Action::BuiltinLoad => {
                (&values.programs, &["echo-marker"])
            }
            Action::Fork => (&values.programs, &["node"]),
            Action::Git | Action::GitClient => (&values.programs, &["git"]),
            Action::GitNetwork => {
                assert_eq!(values.programs[0].name, "git");
                (&values.hosts, &["contact.example"])
            }
            Action::Browser => {
                assert_eq!(values.programs[0].name, "(a program chosen at run time)");
                (&values.hosts, &["(host given at run time)"])
            }
            Action::ProgramUnknown => (&values.programs, &["(a program chosen at run time)"]),
            Action::Chdir => (&values.reads, &["~/.ssh/id"]),
            Action::ReadGlob => (&values.reads, &["~/.ssh/*"]),
            Action::Worker => {
                assert_eq!(output.edges[0].path, "./worker.js");
                return;
            }
            Action::DynamicLoad => {
                assert!(
                    values
                        .unfollowed
                        .iter()
                        .any(|item| item.reason == Reason::LoadsCodeAtRunTime && item.line == 7)
                );
                return;
            }
            Action::Url
            | Action::UrlSecond
            | Action::Host
            | Action::Socket
            | Action::SocketObject => (&values.hosts, &["contact.example"]),
            Action::XhrOpen => (&values.hosts, &["contact.example"]),
            Action::XhrConstructor => (&values.hosts, &[]),
            Action::Listen => (&values.hosts, &["(listens for connections)"]),
            Action::Network | Action::NetworkClient => {
                (&values.hosts, &["(host given at run time)"])
            }
            Action::Write | Action::Open | Action::OpenHandle => (&values.writes, &["first"]),
            Action::WriteUnknown => (&values.writes, &["(path built at run time)"]),
            Action::EnvFile => (&values.reads, &[".env.fixture"]),
            Action::Move => (&values.writes, &["first", "second"]),
            Action::Copy => (&values.writes, &["second"]),
            Action::Read | Action::ReadFile => (&values.reads, &["~/.ssh/id"]),
            Action::Metadata => {
                assert!(values.unfollowed.is_empty(), "{source}");
                (&values.reads, &[])
            }
            Action::Env => (&values.env, &["TOKEN"]),
            Action::WholeEnv => (&values.env, &["(whole environment)"]),
            Action::Dotenv => (&values.reads, &[".env"]),
            Action::Load | Action::RequireFactory => {
                assert_eq!(output.edges.len(), 1, "{source}");
                let edge = &output.edges[0];
                assert_eq!(
                    (edge.path.as_str(), edge.file.as_str(), edge.line),
                    ("./local.js", "fixture.js", 7)
                );
                return;
            }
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
