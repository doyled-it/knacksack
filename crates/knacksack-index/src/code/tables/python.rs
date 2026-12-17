#[derive(Clone, Copy)]
pub(super) enum Call {
    Program,
    Spawn,
    Shell,
    Network,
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
                    Network => ("'https://example.test/path'", "example.test"),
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
                    Dynamic | Load | Import | Access => ("subject, computed", ""),
                };
                let expression = name.strip_prefix("@path.").map_or_else(
                    || name.clone(),
                    |method| {
                        let path = if matches!(rule, ReadPath) { "~/.ssh/id" } else { "out" };
                        format!("pathlib.Path('{path}').{method}")
                    },
                );
                let script = format!("{expression}({argument})");
                let findings = read_python(&script, "table.py", 1, &mut Budget::default()).findings;
                let items = match rule {
                    Program | Spawn | Shell => &findings.programs,
                    Network => &findings.hosts,
                    ReadPath | Read | Dotenv => &findings.reads,
                    Env => &findings.env,
                    Dynamic | Load | Import | Access => {
                        let expected = match rule {
                            Dynamic => Reason::RunsCodeBuiltAtRunTime,
                            Load => Reason::LoadsCodeAtRunTime,
                            Import if name == "__import__" => Reason::LoadsCodeAtRunTime,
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
    requests => ("requests.*", Network),
    httpx => ("httpx.*", Network),
    aiohttp => ("aiohttp.*", Network),
    socket_socket => ("socket.socket", Network),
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
    _path_rename => ("@path.rename", MovePath),
    _path_replace => ("@path.replace", MovePath),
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
}
