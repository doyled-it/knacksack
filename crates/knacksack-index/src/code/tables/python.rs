#[derive(Clone, Copy)]
pub(super) enum Call {
    Program,
    Spawn,
    Shell,
    Network,
    Open,
    PathOpen,
    ReadPath,
    WritePath,
    MovePath,
    Write,
    Move,
    Copy,
    Temp,
    TempIfKept,
    Env,
    Dynamic,
    Import,
    Access,
}

use Call::*;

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
                    Network => ("'https://example.test/path'", "example.test"),
                    Open => ("'out', mode='w+'", "out"),
                    PathOpen => ("'a'", "out"),
                    ReadPath => ("", "~/.ssh/id"),
                    WritePath => ("", "out"),
                    MovePath => ("'target'", "out"),
                    Write => ("'out'", "out"),
                    Move => ("'out', 'target'", "out"),
                    Copy => ("'source', 'out'", "out"),
                    Temp => ("dir='out'", "out"),
                    TempIfKept => ("dir='out', delete=False", "out"),
                    Env => ("'lower_case'", "lower_case"),
                    Dynamic | Import | Access => ("subject, computed", ""),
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
                    ReadPath => &findings.reads,
                    Env => &findings.env,
                    Dynamic | Import | Access => {
                        let expected = match rule {
                            Dynamic => Reason::RunsCodeBuiltAtRunTime,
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
    urllib_request_request => ("urllib.request.Request", Network),
    urllib3 => ("urllib3.*", Network),
    http_client => ("http.client.*", Network),
    requests => ("requests.*", Network),
    httpx => ("httpx.*", Network),
    aiohttp => ("aiohttp.*", Network),
    socket_socket => ("socket.socket", Network),
    socket_create_connection => ("socket.create_connection", Network),
    ftplib => ("ftplib.*", Network),
    smtplib => ("smtplib.*", Network),
    telnetlib => ("telnetlib.*", Network),
    websockets_connect => ("websockets.connect", Network),
    paramiko => ("paramiko.*", Network),
    open => ("open", Open),
    io_open => ("io.open", Open),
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
    eval => ("eval", Dynamic),
    exec => ("exec", Dynamic),
    compile => ("compile", Dynamic),
    pickle_load => ("pickle.load", Dynamic),
    pickle_loads => ("pickle.loads", Dynamic),
    marshal_loads => ("marshal.loads", Dynamic),
    runpy_run_module => ("runpy.run_module", Dynamic),
    runpy_run_path => ("runpy.run_path", Dynamic),
    import => ("__import__", Import),
    importlib_import_module => ("importlib.import_module", Import),
    getattr => ("getattr", Access),
}
