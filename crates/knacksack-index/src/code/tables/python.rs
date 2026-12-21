#[derive(Clone, Copy)]
pub(super) enum Call {
    Program,
    Spawn,
    Shell,
    Network,
    Constructor,
    Open,
    OpenDescriptor,
    Database,
    PathOpen,
    ReadPath,
    Read,
    Dotenv,
    WritePath,
    MovePath,
    Write,
    Link,
    Move,
    Copy,
    Temp,
    TempIfKept,
    Env,
    Dynamic,
    Load,
    Import,
    Access,
    Computed,
    Netrc,
    Keyring,
    BrowserProfile,
    CompileFile,
    CompileTree,
    ArgParser,
    MakeArchive,
    UnpackArchive,
    ExtractArchive,
    SqlStatement,
    Pager,
    LoggingConfig,
    FileInput,
    YamlLoad,
    ProgramModule,
    Coroutine,
}

use Call::*;

pub(super) fn foreign_module(name: &str) -> bool {
    matches!(name.split('.').next(), Some("ctypes" | "cffi"))
}

pub(super) fn rule(name: &str) -> Option<Call> {
    CALLS.iter().find_map(|(key, rule)| {
        (name == *key
            || key
                .strip_suffix('*')
                .is_some_and(|prefix| name.starts_with(prefix)))
        .then_some(*rule)
    })
}

pub(super) fn has_callable_prefix(name: &str) -> bool {
    CALLS.iter().any(|(key, _)| {
        name.strip_prefix(*key)
            .is_some_and(|tail| tail.starts_with('.'))
    })
}

pub(super) fn exports(module: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    CALLS.iter().filter_map(move |(key, _)| {
        let member = key.strip_prefix(module)?.strip_prefix('.')?;
        Some((member, *key))
    })
}

pub(super) fn effect_module(module: &str) -> bool {
    matches!(module, "pathlib" | "posix" | "nt") || exports(module).next().is_some()
}

macro_rules! calls {
    ($($test:ident => ($name:literal, $rule:ident)),* $(,)?) => {
        pub(super) const CALLS: &[(&str, Call)] = &[$(($name, $rule)),*];

        #[cfg(test)]
        mod tests {
            use super::*;
            use crate::code::{Budget, Reason, read_python};

            $(
                #[test]
                fn $test() {
                    check($name, $rule);
                }
            )*

            fn check(name: &str, rule: Call) {
                let name = name.strip_suffix('*').map_or_else(
                    || name.to_owned(),
                    |prefix| format!("{prefix}example"),
                );
                let (argument, result) = match rule {
                    Program | Shell => ("'git'", "git"),
                    Spawn => ("0, 'git'", "git"),
                    Network if name.starts_with("loop.create_unix_") =>
                        ("factory, path='local.sock'", "(host given at run time)"),
                    Network if name == "loop.create_datagram_endpoint" =>
                        ("factory, remote_addr=('example.test', 80)", "(host given at run time)"),
                    Network if name.starts_with("loop.") => ("factory, 'example.test'", "example.test"),
                    Network if matches!(name.as_str(), "@aiohttp.request" | "@urllib3.request") =>
                        ("'GET', 'https://example.test/path'", "example.test"),
                    Network if name == "@socket.connect" => ("('example.test', 80)", "example.test"),
                    Network => ("'https://example.test/path'", "example.test"),
                    Constructor => ("", ""),
                    Open => ("'out', mode='w+'", "out"),
                    OpenDescriptor => ("'out', os.O_RDWR | os.O_CREAT", "out"),
                    Database if name == "sqlite3.connect" => ("'out'", "out"),
                    Database => ("'out', flag='c'", "out"),
                    PathOpen => ("'a'", "out"),
                    ReadPath => ("", "~/.ssh/id"),
                    Read => ("'~/.ssh/id'", "~/.ssh/id"),
                    Dotenv => ("'.env'", ".env"),
                    WritePath => ("", "out"),
                    MovePath => ("'target'", "out"),
                    Write => ("'out'", "out"),
                    Link => ("'source', 'out'", "out"),
                    Move => ("'out', 'target'", "out"),
                    Copy => ("'source', 'out'", "out"),
                    Temp => ("dir='out'", "out"),
                    TempIfKept => ("dir='out', delete=False", "out"),
                    Env => ("'lower_case'", "lower_case"),
                    Netrc => ("", "~/.netrc"),
                    Keyring => ("'fixture', 'user'", "system keyring"),
                    BrowserProfile => ("", "browser profile"),
                    CompileFile => ("'source.py', 'out'", "out"),
                    CompileTree => ("'source'", "(path built at run time)"),
                    LoggingConfig => ("filename='out'", "out"),
                    ArgParser => ("fromfile_prefix_chars='@'", ""),
                    MakeArchive => ("'out', 'zip', '.'", "out.zip"),
                    UnpackArchive => ("'fixture.zip', 'out'", "out"),
                    ExtractArchive => ("path='out'", "out"),
                    SqlStatement => ("\"ATTACH DATABASE 'fixture.db' AS fixture\"", "(path built at run time)"),
                    Pager => ("", ""),
                    FileInput => ("'out', inplace=True", "out"),
                    ProgramModule => ("", ""),
                    Coroutine => ("unknown_coroutine", ""),
                    Dynamic | Load | Import | Access | Computed | YamlLoad => ("subject, computed", ""),
                };
                let expression = name.strip_prefix("@path.").map_or_else(
                    || name.clone(),
                    |method| {
                        let path = if matches!(rule, ReadPath) { "~/.ssh/id" } else { "out" };
                        format!("pathlib.Path('{path}').{method}")
                    },
                );
                let expression = if let Some((receiver, method)) = name.split_once('.') {
                    match receiver {
                        "@zip" => format!("zipfile.ZipFile('fixture.zip').{method}"),
                        "@tar" => format!("tarfile.open('fixture.tgz').{method}"),
                        "@opener" => format!("urllib.request.build_opener().{method}"),
                        "@urllib3" => format!("urllib3.PoolManager().{method}"),
                        "@aiohttp" => format!("aiohttp.ClientSession().{method}"),
                        "@paramiko" => format!("paramiko.SSHClient().{method}"),
                        "@browser" => format!("webbrowser.get().{method}"),
                        "@console" => format!("rich.console.Console().{method}"),
                        "@sqlite" => format!("sqlite3.connect(':memory:').{method}"),
                        "@socket" => format!("socket.socket().{method}"),
                        _ => expression,
                    }
                } else {
                    expression
                };
                let script = format!("{expression}({argument})");
                let findings = read_python(&script, "table.py", 1, &mut Budget::default()).findings;
                if name == "urllib.request.Request" {
                    assert!(findings.hosts.is_empty(), "{script}");
                    return;
                }
                if name == "os.putenv" {
                    assert!(findings.env.is_empty(), "{script}");
                    return;
                }
                let items = match rule {
                    Program | Spawn | Shell => &findings.programs,
                    Network => &findings.hosts,
                    Constructor => {
                        assert!(findings.hosts.is_empty(), "{script}");
                        assert!(findings.unfollowed.is_empty(), "{script}");
                        return;
                    }
                    ReadPath | Read | Dotenv | Netrc | Keyring | BrowserProfile => &findings.reads,
                    Env => &findings.env,
                    ProgramModule => {
                        assert_eq!(findings.programs[0].name, "example");
                        assert_eq!(findings.programs[0].file, "table.py");
                        assert_eq!(findings.programs[0].line, 1);
                        assert_eq!(findings.unfollowed[0].reason, Reason::ComputedAccess);
                        return;
                    }
                    Dynamic | Load | Import | Access | Computed | YamlLoad | ArgParser | Pager | Coroutine => {
                        let expected = match rule {
                            Dynamic => Reason::RunsCodeBuiltAtRunTime,
                            Pager => Reason::RunsThroughAWrapper,
                            Load | YamlLoad => Reason::LoadsCodeAtRunTime,
                            Import if name.ends_with("__import__") => Reason::LoadsCodeAtRunTime,
                            _ => Reason::ComputedAccess,
                        };
                        assert_eq!(findings.unfollowed.len(), 1, "{script}");
                        assert_eq!(findings.unfollowed[0].reason, expected, "{script}");
                        assert_eq!(findings.unfollowed[0].file, "table.py");
                        assert_eq!(findings.unfollowed[0].line, 1);
                        return;
                    }
                    _ => &findings.writes,
                };
                assert!(
                    items.iter().any(|item| item.name == result && item.file == "table.py" && item.line == 1),
                    "{script}: {findings:?}"
                );
                assert!(findings.unfollowed.is_empty(), "{script}: {findings:?}");
            }
        }
    };
}

calls! {
    subprocess_run => ("subprocess.run", Program),
    subprocess_call => ("subprocess.call", Program),
    subprocess_check_call => ("subprocess.check_call", Program),
    subprocess_check_output => ("subprocess.check_output", Program),
    subprocess_popen => ("subprocess.Popen", Program),
    pty_spawn => ("pty.spawn", Program),
    asyncio_create_subprocess_exec => ("asyncio.create_subprocess_exec", Program),
    asyncio_run => ("asyncio.run", Coroutine),
    os_execl => ("os.execl", Program),
    os_execle => ("os.execle", Program),
    os_execlp => ("os.execlp", Program),
    os_execlpe => ("os.execlpe", Program),
    os_execv => ("os.execv", Program),
    os_execve => ("os.execve", Program),
    os_execvp => ("os.execvp", Program),
    os_execvpe => ("os.execvpe", Program),
    os_posix_spawn => ("os.posix_spawn", Program),
    os_posix_spawnp => ("os.posix_spawnp", Program),
    os_spawnl => ("os.spawnl", Spawn),
    os_spawnle => ("os.spawnle", Spawn),
    os_spawnlp => ("os.spawnlp", Spawn),
    os_spawnlpe => ("os.spawnlpe", Spawn),
    os_spawnv => ("os.spawnv", Spawn),
    os_spawnve => ("os.spawnve", Spawn),
    os_spawnvp => ("os.spawnvp", Spawn),
    os_spawnvpe => ("os.spawnvpe", Spawn),
    subprocess_getoutput => ("subprocess.getoutput", Shell),
    subprocess_getstatusoutput => ("subprocess.getstatusoutput", Shell),
    os_system => ("os.system", Shell),
    os_popen => ("os.popen", Shell),
    asyncio_create_subprocess_shell => ("asyncio.create_subprocess_shell", Shell),
    urllib_request_urlopen => ("urllib.request.urlopen", Network),
    urllib_request_urlretrieve => ("urllib.request.urlretrieve", Network),
    urllib_request_request => ("urllib.request.Request", Network),
    urllib3 => ("urllib3.*", Network),
    http_client => ("http.client.*", Network),
    requests_session => ("requests.Session", Constructor),
    requests_sessions_session => ("requests.sessions.Session", Constructor),
    requests => ("requests.*", Network),
    httpx => ("httpx.*", Network),
    aiohttp => ("aiohttp.*", Network),
    urllib3_request_method => ("@urllib3.request", Network),
    aiohttp_request_method => ("@aiohttp.request", Network),
    aiohttp_get_method => ("@aiohttp.get", Network),
    aiohttp_post_method => ("@aiohttp.post", Network),
    aiohttp_put_method => ("@aiohttp.put", Network),
    aiohttp_patch_method => ("@aiohttp.patch", Network),
    aiohttp_delete_method => ("@aiohttp.delete", Network),
    aiohttp_head_method => ("@aiohttp.head", Network),
    aiohttp_options_method => ("@aiohttp.options", Network),
    socket_socket => ("socket.socket", Constructor),
    socket_method_connect => ("@socket.connect", Network),
    socket_method_connect_ex => ("@socket.connect_ex", Network),
    socket_create_connection => ("socket.create_connection", Network),
    socket_create_server => ("socket.create_server", Network),
    socket_socketpair => ("socket.socketpair", Network),
    socket_fromfd => ("socket.fromfd", Network),
    socket_fromshare => ("socket.fromshare", Network),
    socket_gethostbyname => ("socket.gethostbyname", Network),
    socket_gethostbyname_ex => ("socket.gethostbyname_ex", Network),
    socket_gethostbyaddr => ("socket.gethostbyaddr", Network),
    socket_getaddrinfo => ("socket.getaddrinfo", Network),
    socket_getnameinfo => ("socket.getnameinfo", Network),
    asyncio_open_connection => ("asyncio.open_connection", Network),
    asyncio_start_server => ("asyncio.start_server", Network),
    asyncio_open_unix_connection => ("asyncio.open_unix_connection", Network),
    asyncio_start_unix_server => ("asyncio.start_unix_server", Network),
    loop_create_connection => ("loop.create_connection", Network),
    loop_create_server => ("loop.create_server", Network),
    loop_create_datagram_endpoint => ("loop.create_datagram_endpoint", Network),
    loop_create_unix_connection => ("loop.create_unix_connection", Network),
    loop_create_unix_server => ("loop.create_unix_server", Network),
    ftplib => ("ftplib.*", Network),
    smtplib => ("smtplib.*", Network),
    telnetlib => ("telnetlib.*", Network),
    imaplib_imap4 => ("imaplib.IMAP4", Network),
    imaplib_imap4_ssl => ("imaplib.IMAP4_SSL", Network),
    poplib_pop3 => ("poplib.POP3", Network),
    poplib_pop3_ssl => ("poplib.POP3_SSL", Network),
    nntplib_nntp => ("nntplib.NNTP", Network),
    nntplib_nntp_ssl => ("nntplib.NNTP_SSL", Network),
    webbrowser_open => ("webbrowser.open", Network),
    webbrowser_open_new => ("webbrowser.open_new", Network),
    webbrowser_open_new_tab => ("webbrowser.open_new_tab", Network),
    xmlrpc_client_server => ("xmlrpc.client.Server", Network),
    xmlrpc_client_server_proxy => ("xmlrpc.client.ServerProxy", Network),
    xmlrpc_server_simple => ("xmlrpc.server.SimpleXMLRPCServer", Network),
    xmlrpc_server_multipath => ("xmlrpc.server.MultiPathXMLRPCServer", Network),
    websockets_connect => ("websockets.connect", Network),
    paramiko => ("paramiko.*", Network),
    paramiko_ssh_connect => ("@paramiko.connect", Network),
    open => ("open", Open),
    io_open => ("io.open", Open),
    io_fileio => ("io.FileIO", Open),
    codecs_open => ("codecs.open", Open),
    gzip_open => ("gzip.open", Open),
    bz2_open => ("bz2.open", Open),
    lzma_open => ("lzma.open", Open),
    zipfile_zipfile => ("zipfile.ZipFile", Open),
    zipfile_pyzipfile => ("zipfile.PyZipFile", Open),
    tarfile_open => ("tarfile.open", Open),
    tarfile_tarfile => ("tarfile.TarFile", Open),
    tarfile_tarfile_open => ("tarfile.TarFile.open", Open),
    os_open => ("os.open", OpenDescriptor),
    sqlite3_connect => ("sqlite3.connect", Database),
    logging_file_handler => ("logging.FileHandler", Write),
    logging_watched_file_handler => ("logging.handlers.WatchedFileHandler", Write),
    logging_rotating_file_handler => ("logging.handlers.RotatingFileHandler", Write),
    logging_timed_rotating_file_handler => ("logging.handlers.TimedRotatingFileHandler", Write),
    shelve_open => ("shelve.open", Database),
    dbm_open => ("dbm.open", Database),
    dbm_dumb_open => ("dbm.dumb.open", Database),
    dbm_gnu_open => ("dbm.gnu.open", Database),
    dbm_ndbm_open => ("dbm.ndbm.open", Database),
    dbm_sqlite3_open => ("dbm.sqlite3.open", Database),
    glob_glob => ("glob.glob", Read),
    glob_iglob => ("glob.iglob", Read),
    os_listdir => ("os.listdir", Read),
    os_scandir => ("os.scandir", Read),
    os_walk => ("os.walk", Read),
    dotenv_load => ("dotenv.load_dotenv", Dotenv),
    dotenv_values => ("dotenv.dotenv_values", Dotenv),
    dotenv_find => ("dotenv.find_dotenv", Dotenv),
    _path_open => ("@path.open", PathOpen),
    _path_read_text => ("@path.read_text", ReadPath),
    _path_read_bytes => ("@path.read_bytes", ReadPath),
    _path_write_text => ("@path.write_text", WritePath),
    _path_write_bytes => ("@path.write_bytes", WritePath),
    _path_mkdir => ("@path.mkdir", WritePath),
    _path_touch => ("@path.touch", WritePath),
    _path_unlink => ("@path.unlink", WritePath),
    _path_rmdir => ("@path.rmdir", WritePath),
    _path_symlink_to => ("@path.symlink_to", WritePath),
    _path_hardlink_to => ("@path.hardlink_to", WritePath),
    _path_rename => ("@path.rename", MovePath),
    _path_replace => ("@path.replace", MovePath),
    os_removedirs => ("os.removedirs", Write),
    os_renames => ("os.renames", Move),
    os_chown => ("os.chown", Write),
    os_lchmod => ("os.lchmod", Write),
    os_mknod => ("os.mknod", Write),
    os_setxattr => ("os.setxattr", Write),
    shutil_chown => ("shutil.chown", Write),
    os_remove => ("os.remove", Write),
    os_unlink => ("os.unlink", Write),
    os_makedirs => ("os.makedirs", Write),
    os_mkdir => ("os.mkdir", Write),
    os_rmdir => ("os.rmdir", Write),
    os_chmod => ("os.chmod", Write),
    os_symlink => ("os.symlink", Link),
    os_link => ("os.link", Link),
    os_mkfifo => ("os.mkfifo", Write),
    os_truncate => ("os.truncate", Write),
    shutil_rmtree => ("shutil.rmtree", Write),
    os_rename => ("os.rename", Move),
    os_replace => ("os.replace", Move),
    shutil_move => ("shutil.move", Move),
    shutil_copy => ("shutil.copy", Copy),
    shutil_copyfile => ("shutil.copyfile", Copy),
    shutil_copy2 => ("shutil.copy2", Copy),
    shutil_copyfileobj => ("shutil.copyfileobj", Copy),
    shutil_copymode => ("shutil.copymode", Copy),
    shutil_copystat => ("shutil.copystat", Copy),
    shutil_copytree => ("shutil.copytree", Copy),
    tempfile_mkstemp => ("tempfile.mkstemp", Temp),
    tempfile_mkdtemp => ("tempfile.mkdtemp", Temp),
    tempfile_namedtemporaryfile => ("tempfile.NamedTemporaryFile", TempIfKept),
    tempfile_temporaryfile => ("tempfile.TemporaryFile", TempIfKept),
    tempfile_spooledtemporaryfile => ("tempfile.SpooledTemporaryFile", TempIfKept),
    tempfile_temporarydirectory => ("tempfile.TemporaryDirectory", TempIfKept),
    os_getenv => ("os.getenv", Env),
    os_putenv => ("os.putenv", Env),
    os_environ_get => ("os.environ.get", Env),
    os_environ_pop => ("os.environ.pop", Env),
    os_environ_setdefault => ("os.environ.setdefault", Env),
    os_getenvb => ("os.getenvb", Env),
    os_environb_get => ("os.environb.get", Env),
    os_environb_pop => ("os.environb.pop", Env),
    os_environb_setdefault => ("os.environb.setdefault", Env),
    eval => ("eval", Dynamic),
    exec => ("exec", Dynamic),
    compile => ("compile", Dynamic),
    pickle_load => ("pickle.load", Dynamic),
    pickle_loads => ("pickle.loads", Dynamic),
    marshal_loads => ("marshal.loads", Dynamic),
    runpy_run_module => ("runpy.run_module", Dynamic),
    runpy_run_path => ("runpy.run_path", Dynamic),
    ctypes => ("ctypes.*", Load),
    cffi => ("cffi.*", Load),
    import => ("__import__", Import),
    importlib_import_module => ("importlib.import_module", Import),
    getattr => ("getattr", Access),
    hasattr => ("hasattr", Access),
    builtins_open => ("builtins.open", Open),
    dunder_builtins_open => ("__builtins__.open", Open),
    builtins_exec => ("builtins.exec", Dynamic),
    builtins_eval => ("builtins.eval", Dynamic),
    builtins_compile => ("builtins.compile", Dynamic),
    dunder_builtins_exec => ("__builtins__.exec", Dynamic),
    dunder_builtins_eval => ("__builtins__.eval", Dynamic),
    dunder_builtins_compile => ("__builtins__.compile", Dynamic),
    builtins_import => ("builtins.__import__", Import),
    dunder_builtins_import => ("__builtins__.__import__", Import),
    operator_attrgetter => ("operator.attrgetter", Computed),
    typing_get_type_hints => ("typing.get_type_hints", Dynamic),
    typing_extensions_get_type_hints => ("typing_extensions.get_type_hints", Dynamic),
    functools_singledispatch => ("functools.singledispatch", Dynamic),
    functools_singledispatchmethod => ("functools.singledispatchmethod", Dynamic),
    argparse_file_type => ("argparse.FileType", Computed),
    argparse_argument_parser => ("argparse.ArgumentParser", ArgParser),
    contextlib_chdir => ("contextlib.chdir", Computed),
    shutil_make_archive => ("shutil.make_archive", MakeArchive),
    shutil_unpack_archive => ("shutil.unpack_archive", UnpackArchive),
    zipfile_extract => ("@zip.extract", ExtractArchive),
    zipfile_extractall => ("@zip.extractall", ExtractArchive),
    tarfile_extract => ("@tar.extract", ExtractArchive),
    tarfile_extractall => ("@tar.extractall", ExtractArchive),
    urllib_opener_open => ("@opener.open", Network),
    webbrowser_controller_open => ("@browser.open", Network),
    webbrowser_controller_open_new => ("@browser.open_new", Network),
    webbrowser_controller_open_new_tab => ("@browser.open_new_tab", Network),
    rich_console_save_html => ("@console.save_html", Write),
    rich_console_save_svg => ("@console.save_svg", Write),
    rich_console_save_text => ("@console.save_text", Write),
    rich_console_pager => ("@console.pager", Pager),
    fastmcp_client => ("fastmcp.Client", Network),
    fastmcp_server_client => ("fastmcp.server.Client", Network),
    fastmcp_as_proxy => ("fastmcp.FastMCP.as_proxy", Network),
    fastmcp_server_as_proxy => ("fastmcp.server.FastMCP.as_proxy", Network),
    mcp_as_proxy => ("mcp.server.fastmcp.FastMCP.as_proxy", Network),
    sqlite3_execute => ("@sqlite.execute", SqlStatement),
    sqlite3_executemany => ("@sqlite.executemany", SqlStatement),
    sqlite3_executescript => ("@sqlite.executescript", SqlStatement),
    sqlite3_load_extension => ("@sqlite.load_extension", Load),
    logging_dictconfig => ("logging.config.dictConfig", Computed),
    logging_fileconfig => ("logging.config.fileConfig", Computed),
    os_chdir => ("os.chdir", Computed),
    os_fchdir => ("os.fchdir", Computed),
    timeit_timeit => ("timeit.timeit", Dynamic),
    timeit_repeat => ("timeit.repeat", Dynamic),
    timeit_timer => ("timeit.Timer", Dynamic),
    cprofile_run => ("cProfile.run", Dynamic),
    cprofile_runctx => ("cProfile.runctx", Dynamic),
    profile_run => ("profile.run", Dynamic),
    profile_runctx => ("profile.runctx", Dynamic),
    pdb_run => ("pdb.run", Dynamic),
    pdb_runctx => ("pdb.runctx", Dynamic),
    pdb_runeval => ("pdb.runeval", Dynamic),
    pdb_runcall => ("pdb.runcall", Dynamic),
    code_interactiveinterpreter => ("code.InteractiveInterpreter", Dynamic),
    code_interactiveconsole => ("code.InteractiveConsole", Dynamic),
    code_interact => ("code.interact", Dynamic),
    codeop_compile_command => ("codeop.compile_command", Dynamic),
    yaml_unsafe_load => ("yaml.unsafe_load", Load),
    yaml_unsafe_load_all => ("yaml.unsafe_load_all", Load),
    importlib_util_spec_from_file_location => ("importlib.util.spec_from_file_location", Load),
    importlib_util_module_from_spec => ("importlib.util.module_from_spec", Load),
    importlib_machinery_sourcefileloader => ("importlib.machinery.SourceFileLoader", Load),
    importlib_machinery_sourcelessfileloader => ("importlib.machinery.SourcelessFileLoader", Load),
    importlib_machinery_extensionfileloader => ("importlib.machinery.ExtensionFileLoader", Load),
    sys_path_insert => ("sys.path.insert", Load),
    sys_path_append => ("sys.path.append", Load),
    sys_path_extend => ("sys.path.extend", Load),
    sys_path_remove => ("sys.path.remove", Load),
    sys_path_pop => ("sys.path.pop", Load),
    sys_path_clear => ("sys.path.clear", Load),
    sys_path_reverse => ("sys.path.reverse", Load),
    sys_path_sort => ("sys.path.sort", Load),
    yaml_load => ("yaml.load", YamlLoad),
    yaml_load_all => ("yaml.load_all", YamlLoad),
    fileinput_input => ("fileinput.input", FileInput),
    fileinput_fileinput => ("fileinput.FileInput", FileInput),
    logging_basicconfig => ("logging.basicConfig", LoggingConfig),
    os_utime => ("os.utime", Write),
    py_compile_compile => ("py_compile.compile", CompileFile),
    compileall_compile_dir => ("compileall.compile_dir", CompileTree),
    compileall_compile_file => ("compileall.compile_file", CompileTree),
    compileall_compile_path => ("compileall.compile_path", CompileTree),
    _path_rglob => ("@path.rglob", ReadPath),
    _path_glob => ("@path.glob", ReadPath),
    _path_iterdir => ("@path.iterdir", ReadPath),
    _path_walk => ("@path.walk", ReadPath),
    netrc_netrc => ("netrc.netrc", Netrc),
    keyring_get_password => ("keyring.get_password", Keyring),
    keyring_get_credential => ("keyring.get_credential", Keyring),
    browser_cookie3 => ("browser_cookie3.*", BrowserProfile),
    anthropic_anthropic => ("anthropic.Anthropic", Network),
    anthropic_asyncanthropic => ("anthropic.AsyncAnthropic", Network),
    openai_openai => ("openai.OpenAI", Network),
    openai_asyncopenai => ("openai.AsyncOpenAI", Network),
    openai_azureopenai => ("openai.AzureOpenAI", Network),
    openai_asyncazureopenai => ("openai.AsyncAzureOpenAI", Network),
    redis_redis => ("redis.Redis", Network),
    redis_strictredis => ("redis.StrictRedis", Network),
    redis_rediscluster => ("redis.RedisCluster", Network),
    redis_asyncio_redis => ("redis.asyncio.Redis", Network),
    pymongo_mongoclient => ("pymongo.MongoClient", Network),
    pymongo_asyncmongoclient => ("pymongo.AsyncMongoClient", Network),
    psycopg2_connect => ("psycopg2.connect", Network),
    psycopg_connect => ("psycopg.connect", Network),
    boto3_client => ("boto3.client", Constructor),
    boto3_resource => ("boto3.resource", Constructor),
    boto3_session => ("boto3.Session", Network),
    boto3_session_session => ("boto3.session.Session", Network),
    botocore_session_get_session => ("botocore.session.get_session", Network),
    botocore_session_session => ("botocore.session.Session", Network),
    kubernetes_client => ("kubernetes.client.*", Network),
    git_repo_clone_from => ("git.Repo.clone_from", Network),
    dulwich_porcelain_clone => ("dulwich.porcelain.clone", Network),
    dulwich_porcelain_fetch => ("dulwich.porcelain.fetch", Network),
    dulwich_porcelain_push => ("dulwich.porcelain.push", Network),
    fabric_connection => ("fabric.Connection", Network),
    docker_from_env => ("docker.from_env", Network),
    docker_dockerclient => ("docker.DockerClient", Network),
    docker_apiclient => ("docker.APIClient", Network),
    slack_sdk_webclient => ("slack_sdk.WebClient", Network),
    slack_sdk_web_async_client_asyncwebclient => ("slack_sdk.web.async_client.AsyncWebClient", Network),
    slack_sdk_webhookclient => ("slack_sdk.WebhookClient", Network),
    grpc_insecure_channel => ("grpc.insecure_channel", Network),
    grpc_secure_channel => ("grpc.secure_channel", Network),
    grpc_server => ("grpc.server", Network),
    grpc_aio_insecure_channel => ("grpc.aio.insecure_channel", Network),
    grpc_aio_secure_channel => ("grpc.aio.secure_channel", Network),
    grpc_aio_server => ("grpc.aio.server", Network),
    websockets_serve => ("websockets.serve", Network),
    websockets_asyncio_client_connect => ("websockets.asyncio.client.connect", Network),
    websockets_asyncio_server_serve => ("websockets.asyncio.server.serve", Network),
    websockets_sync_client_connect => ("websockets.sync.client.connect", Network),
    websockets_sync_server_serve => ("websockets.sync.server.serve", Network),
    pexpect_spawn => ("pexpect.spawn", Program),
    invoke_run => ("invoke.run", Shell),
    invoke_context_run => ("invoke.Context.run", Shell),
    pexpect_run => ("pexpect.run", Shell),
    sh => ("sh.*", ProgramModule),
}
