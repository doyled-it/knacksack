use super::*;
use knacksack::exec_support::write_executable;
use landlock::{ABI, RestrictSelf};
use predicates::str::contains;
use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    time::Duration,
};

fn abi() -> ABI {
    let abi = ABI::from(
        RestrictSelf::default()
            .no_new_privs(false)
            .apply()
            .unwrap()
            .landlock,
    );
    eprintln!("Landlock ABI {abi}");
    abi
}

fn fixture() -> Option<TempDir> {
    if abi() == ABI::Unsupported {
        assert_ne!(
            std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
            Ok("1"),
            "Landlock is required"
        );
        eprintln!("Skipping Landlock contract test because Landlock is unavailable");
        return None;
    }
    Some(tempfile::tempdir().unwrap())
}

fn exec(scratch: &TempDir, table: &PowerTable) -> Command {
    let mut command = isolated(cargo_bin_cmd!("ks"), scratch);
    command.args(["exec", "--part", PART, "--powers", &powers(table)]);
    command
}

fn shell(scratch: &TempDir, table: &PowerTable, script: &str) -> Command {
    let mut command = exec(scratch, table);
    command.args(["--command-b64", &URL_SAFE_NO_PAD.encode(script)]);
    command
}

#[test]
fn unavailable_landlock_fails_closed() {
    if abi() != ABI::Unsupported {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    for (args, code) in [(&[][..], 126), (&["--blocking"][..], 2)] {
        exec(&scratch, &PowerTable::default())
            .args(args)
            .args(["--", "/bin/sh", "-c", "echo started"])
            .assert()
            .code(code)
            .stdout("")
            .stderr(failure("Linux Landlock is unavailable"));
    }
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn unavailable_declared_programs_do_not_prevent_launch() {
    let Some(scratch) = fixture() else { return };
    let table = PowerTable {
        exec: vec![
            "C:/Program Files/Git/bin/bash.exe".into(),
            "knacksack-test-missing-program".into(),
        ],
        ..PowerTable::default()
    };
    shell(&scratch, &table, "printf ready")
        .assert()
        .success()
        .stdout("ready")
        .stderr("");
}

#[test]
fn system_shells_can_read_here_documents() {
    let Some(scratch) = fixture() else { return };
    let mut table = PowerTable {
        exec: vec!["cat".into()],
        ..PowerTable::default()
    };
    // Exceed Bash's here-document pipe capacity to exercise its TMPDIR fallback.
    let long_line = "x".repeat(128 * 1024);
    let script = scratch.path().join("heredoc");
    fs::write(
        &script,
        format!("{HERE_DOCUMENT_SCRIPT}cat <<'LARGE'\n{long_line}\nLARGE\n"),
    )
    .unwrap();
    table.fs.read.push("~/heredoc".into());
    for shell in ["/bin/bash", "/bin/dash"] {
        exec(&scratch, &table)
            .args(["--", shell])
            .arg(&script)
            .assert()
            .success()
            .stdout(format!(
                "plain here-document\nnested here-document\n{long_line}\n"
            ))
            .stderr("");
    }
}

#[test]
fn stdio_exit_status_and_compound_shell() {
    let Some(scratch) = fixture() else { return };
    let table = PowerTable {
        exec: vec!["cat".into()],
        ..PowerTable::default()
    };
    shell(
        &scratch,
        &table,
        "cat | cat && printf 'hook error\n' >&2 && exit 17",
    )
    .write_stdin("hook input\n")
    .assert()
    .code(17)
    .stdout("hook input\n")
    .stderr("hook error\n");
}

#[test]
fn filesystem_grants_and_private_tmpdir() {
    let Some(scratch) = fixture() else { return };
    let home = scratch.path();
    fs::create_dir(home.join("output")).unwrap();
    fs::write(home.join("private"), "declared read").unwrap();
    let default = PowerTable::default();
    exec(&scratch, &default)
        .args(["--", "/bin/cat", "private"])
        .assert()
        .failure()
        .stdout("")
        .stderr(contains("Permission denied"));
    shell(&scratch, &default, "printf denied > 'output/data'")
        .assert()
        .failure()
        .stderr(contains("Permission denied"));
    assert!(!home.join("output/data").exists());

    let mut table = PowerTable::default();
    table.fs.read.push("~/private".into());
    table.fs.write.push("~/output".into());
    table.exec.push("cat".into());
    let out = shell(
        &scratch,
        &table,
        r#"cat private > output/data &&
            printf temporary > "$TMPDIR/data" &&
            cat "$TMPDIR/data" &&
            printf '\n%s' "$TMPDIR""#,
    )
    .env("TMPDIR", home)
    .assert()
    .success()
    .stderr("")
    .get_output()
    .stdout
    .clone();
    let out = String::from_utf8(out).unwrap();
    let (temporary, tmp) = out.split_once('\n').unwrap();
    assert_eq!(temporary, "temporary");
    assert!(Path::new(tmp).starts_with(home.join("state/sandbox/tmp")));
    assert_eq!(
        fs::read_to_string(home.join("output/data")).unwrap(),
        "declared read"
    );
}

#[test]
fn executable_grants_and_environment_filtering() {
    let Some(scratch) = fixture() else { return };
    let program = scratch.path().join("helper");
    write_executable(
        &program,
        "#!/bin/sh\nprintf '%s:%s' \"$KS_ALLOWED\" \"${KS_SECRET-unset}\"\n",
    );
    let mut table = PowerTable::default();
    table.fs.read.push("~/helper".into());
    let run = |table: &PowerTable| {
        let mut command = exec(&scratch, table);
        command
            .env("KS_ALLOWED", "allowed")
            .env("KS_SECRET", "secret")
            .args(["--", "/bin/sh", "-c", "./helper"]);
        command
    };
    run(&table)
        .assert()
        .code(126)
        .stderr(contains("Permission denied"));
    table.exec.push("./helper".into());
    table.env.push("KS_ALLOWED".into());
    run(&table).assert().success().stdout("allowed:unset");

    let mut directory_grant = PowerTable::default();
    fs::create_dir(scratch.path().join("programs")).unwrap();
    directory_grant.exec.push("~/programs".into());
    exec(&scratch, &directory_grant)
        .args(["--", "/bin/sh", "-c", "echo started"])
        .assert()
        .code(126)
        .stdout("")
        .stderr(contains("a sandbox executable is not a regular file"));
}

#[test]
fn system_runtimes_can_start() {
    let Some(scratch) = fixture() else { return };
    for (program, args) in [
        ("/bin/sh", &["-c", "printf ready >/dev/null"][..]),
        ("/bin/bash", &["-c", "read -r -N 4 bytes </dev/urandom"][..]),
        (
            "/usr/bin/python3",
            &["-c", "import ssl, socket; ssl.create_default_context()"][..],
        ),
        ("/usr/bin/git", &["--version"][..]),
        ("/usr/bin/curl", &["--version"][..]),
    ] {
        if !Path::new(program).is_file() {
            eprintln!("Skipping unavailable runtime {program}");
            continue;
        }
        exec(&scratch, &PowerTable::default())
            .args(["--", program])
            .args(args)
            .assert()
            .success()
            .stderr("");
    }
}

#[test]
fn custom_loader_requires_a_read_only_location() {
    use std::os::unix::ffi::OsStrExt;

    let Some(scratch) = fixture() else { return };
    let mut image = fs::read("/bin/true").unwrap();
    let loaders = [
        b"/lib/ld-linux-aarch64.so.1\0".as_slice(),
        b"/lib64/ld-linux-x86-64.so.2\0".as_slice(),
        b"/lib/ld-musl-aarch64.so.1\0".as_slice(),
        b"/lib/ld-musl-x86_64.so.1\0".as_slice(),
    ];
    let Some((offset, original)) = loaders.into_iter().find_map(|loader| {
        image
            .windows(loader.len())
            .position(|bytes| bytes == loader)
            .map(|offset| (offset, loader))
    }) else {
        assert_ne!(
            std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
            Ok("1"),
            "the custom loader fixture needs a supported system ELF runtime"
        );
        return;
    };
    let loaders = tempfile::tempdir_in("/tmp").unwrap();
    let parent = loaders.path().canonicalize().unwrap();
    let loader = parent.join("l".repeat(original.len() - parent.as_os_str().as_bytes().len() - 2));
    let source = Path::new(std::ffi::OsStr::from_bytes(&original[..original.len() - 1]));
    fs::copy(source, &loader).unwrap();
    let dest = loader.as_os_str().as_bytes();
    assert_eq!(dest.len() + 1, original.len());
    image[offset..offset + dest.len()].copy_from_slice(dest);
    let probe = scratch.path().join("probe");
    fs::copy("/bin/true", &probe).unwrap();
    fs::write(&probe, image).unwrap();

    let mut table = PowerTable::default();
    exec(&scratch, &table)
        .arg("--")
        .arg(&probe)
        .assert()
        .success();
    table.exec.push(probe.to_str().unwrap().into());
    exec(&scratch, &table)
        .args(["--", "/bin/sh", "-c", "exec \"$1\"", "sh"])
        .arg(&probe)
        .assert()
        .success();
    table.fs.write.push(parent.to_str().unwrap().into());
    exec(&scratch, &table)
        .arg("--")
        .arg(&probe)
        .assert()
        .code(126)
        .stderr(contains(loader.to_str().unwrap()));
}

#[test]
fn network_policy_uses_tcp_only_when_hosts_are_absent() {
    let Some(scratch) = fixture() else { return };
    let level = abi();
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let socket_path = scratch.path().join("local.sock");
    let unix = UnixListener::bind(&socket_path).unwrap();
    unix.set_nonblocking(true).unwrap();
    let program = std::env::current_exe().unwrap();

    for declared in [false, true] {
        let table = PowerTable {
            net: if declared {
                vec!["example.org".into()]
            } else {
                vec![]
            },
            env: vec![
                "KS_TCP".into(),
                "KS_TCP_DENIED".into(),
                "KS_UDP".into(),
                "KS_UNIX".into(),
            ],
            ..PowerTable::default()
        };
        exec(&scratch, &table)
            .arg("--")
            .arg(&program)
            .args(["--ignored", "--exact", "linux::network_child"])
            .env("KS_TCP", tcp.local_addr().unwrap().to_string())
            .env(
                "KS_TCP_DENIED",
                if !declared && level >= ABI::V4 {
                    "1"
                } else {
                    "0"
                },
            )
            .env("KS_UDP", udp.local_addr().unwrap().to_string())
            .env("KS_UNIX", &socket_path)
            .assert()
            .success();
        let mut byte = [0];
        assert_eq!(udp.recv(&mut byte).unwrap(), 1);
        assert_eq!(&byte, b"u");
        unix.accept().unwrap().0.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"s");
    }
}

#[test]
#[ignore = "invoked through ks exec by the network contract"]
fn network_child() {
    let address = std::env::var("KS_TCP").unwrap();
    let connect = TcpStream::connect(&address);
    let bind = TcpListener::bind("127.0.0.1:0");
    if std::env::var("KS_TCP_DENIED").unwrap() == "1" {
        let denied = Some(rustix::io::Errno::ACCESS.raw_os_error());
        assert_eq!(connect.unwrap_err().raw_os_error(), denied);
        assert_eq!(bind.unwrap_err().raw_os_error(), denied);
    } else {
        assert!(connect.is_ok(), "{connect:?}");
        assert!(bind.is_ok(), "{bind:?}");
    }

    // Landlock's TCP restrictions leave UDP usable.
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    assert_eq!(
        udp.send_to(b"u", std::env::var("KS_UDP").unwrap()).unwrap(),
        1
    );
    // The abstract Unix socket scope leaves pathname sockets usable, including
    // sockets outside the filesystem grants.
    UnixStream::connect(std::env::var_os("KS_UNIX").unwrap())
        .and_then(|mut socket| socket.write_all(b"s"))
        .unwrap_or_else(|err: io::Error| panic!("{err}"));
}
