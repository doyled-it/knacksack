use std::ffi::{OsStr, OsString};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::powers::PowerTable;

use super::capability::{Capability, Enforcement, Mode, Os};
use super::env::{REMOVE_WITH_PROXY, filter_env, proxy_env, temp_overrides};
use super::hosts::{Allowlist, HostRule, is_internal_address};
use super::policy::{Context, Policy, Resolver};
use super::seatbelt::{SANDBOX_EXEC, profile, sandbox_exec_args};

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

#[test]
fn detected_capability_feeds_enforcement() {
    use Mode::{Enforced, NotEnforced};

    let capability = Capability::detect();
    let enforcement = Enforcement::for_capability(&capability);
    assert_eq!(capability.os, Os::current());
    assert_eq!(enforcement.fs, enforcement.exec);
    match capability.os {
        Os::Macos => {
            assert_eq!(capability.sandbox_exec, Path::new(SANDBOX_EXEC).is_file());
            assert_eq!(enforcement.is_full(), capability.sandbox_exec);
        }
        Os::Linux => {
            #[cfg(target_os = "linux")]
            {
                use landlock::{ABI, RestrictSelf};

                let abi = ABI::from(
                    RestrictSelf::default()
                        .no_new_privs(false)
                        .apply()
                        .unwrap()
                        .landlock,
                );
                eprintln!("Landlock ABI {abi}");
                assert_eq!(
                    capability.landlock_abi,
                    (abi != ABI::Unsupported).then_some(abi as u8)
                );
                let filesystem = if abi >= ABI::V1 {
                    Enforced
                } else {
                    NotEnforced
                };
                let tcp = if abi >= ABI::V4 {
                    Enforced
                } else {
                    NotEnforced
                };
                assert_eq!(enforcement.fs, filesystem);
                assert_eq!(enforcement.net_when_none, tcp);
            }
            assert!(!capability.sandbox_exec);
            assert_eq!(enforcement.env, Enforced);
            assert_eq!(enforcement.net_when_declared, NotEnforced);
        }
        Os::Windows | Os::Other => assert!(enforcement.is_none()),
    }
}

#[test]
fn enforcement_matrix() {
    use Mode::{Enforced as Yes, NotEnforced as No};

    for (os, abi, sandbox_exec, modes, missing) in [
        (Os::Macos, None, true, [Yes; 5], &[][..]),
        (
            Os::Macos,
            Some(4),
            false,
            [No; 5],
            &["fs", "exec", "env", "net"],
        ),
        (
            Os::Linux,
            Some(4),
            false,
            [Yes, Yes, Yes, No, Yes],
            &["net"],
        ),
        (
            Os::Linux,
            Some(8),
            false,
            [Yes, Yes, Yes, No, Yes],
            &["net"],
        ),
        (Os::Linux, Some(1), false, [Yes, Yes, Yes, No, No], &["net"]),
        (Os::Linux, Some(2), false, [Yes, Yes, Yes, No, No], &["net"]),
        (Os::Linux, Some(3), false, [Yes, Yes, Yes, No, No], &["net"]),
        (
            Os::Linux,
            Some(0),
            false,
            [No, No, Yes, No, No],
            &["fs", "exec", "net"],
        ),
        (
            Os::Linux,
            None,
            false,
            [No, No, Yes, No, No],
            &["fs", "exec", "net"],
        ),
        (
            Os::Windows,
            Some(8),
            true,
            [No; 5],
            &["fs", "exec", "env", "net"],
        ),
        (
            Os::Other,
            None,
            false,
            [No; 5],
            &["fs", "exec", "env", "net"],
        ),
    ] {
        let result = Enforcement::for_capability(&Capability {
            os,
            landlock_abi: abi,
            sandbox_exec,
        });
        assert_eq!(
            [
                result.fs,
                result.exec,
                result.env,
                result.net_when_declared,
                result.net_when_none
            ],
            modes,
            "{os:?} {abi:?}"
        );
        assert_eq!(result.not_enforced(), missing);
        assert_eq!(result.is_full(), missing.is_empty());
        assert_eq!(result.is_none(), missing.len() == 4);
        assert_eq!(result.udp_open, os == Os::Linux);
        assert_eq!(result.fs_sockets_open, os == Os::Linux);
        assert_eq!(
            result.truncate_open,
            os == Os::Linux && matches!(abi, Some(1 | 2))
        );
        assert_eq!(result.exec_by_name_only, os == Os::Linux);
    }
}

#[test]
fn elf_interpreter_supports_both_classes_and_byte_orders() {
    use super::elf::interpreter;

    let loader = b"/example.org/runtime/ld.so\0";
    for (class, header_size, entry_size, e_phoff, e_phentsize, p_offset, p_filesz) in
        [(1, 52, 32, 28, 42, 4, 16), (2, 64, 56, 32, 54, 8, 32)]
    {
        for little_endian in [true, false] {
            let data = header_size + entry_size;
            let mut elf = vec![0; data + loader.len() + 1];
            elf[..7].copy_from_slice(&[
                0x7f,
                b'E',
                b'L',
                b'F',
                class,
                if little_endian { 1 } else { 2 },
                1,
            ]);
            let mut number = |offset: usize, width: usize, value: u64| {
                let raw = if little_endian {
                    value.to_le_bytes()
                } else {
                    value.to_be_bytes()
                };
                let start = if little_endian { 0 } else { 8 - width };
                elf[offset..offset + width].copy_from_slice(&raw[start..start + width]);
            };
            let word_size = if class == 1 { 4 } else { 8 };
            number(16, 2, 2);
            number(20, 4, 1);
            number(e_phoff, word_size, header_size as u64);
            number(e_phentsize, 2, entry_size as u64);
            number(e_phentsize + 2, 2, 1);
            number(header_size, 4, 3);
            number(header_size + p_offset, word_size, data as u64);
            number(header_size + p_filesz, word_size, loader.len() as u64);
            elf[data..data + loader.len()].copy_from_slice(loader);
            assert_eq!(interpreter(&elf), Some(&loader[..loader.len() - 1]));
            assert_eq!(interpreter(&elf[..data]), None);
            elf[data + loader.len() - 1] = b'x';
            assert_eq!(interpreter(&elf), None);
        }
    }
    assert_eq!(interpreter(b"#!/bin/sh\n"), None);
}

#[test]
fn hosts_match_exact_names_subdomains_and_ports() {
    let exact = HostRule::parse("API.Example.org.").unwrap();
    assert!(exact.allows("api.example.ORG.", 80));
    assert!(exact.allows("API.EXAMPLE.ORG", 443));
    assert!(!exact.allows("x.api.example.org", 443));
    assert!(!exact.allows("api.example.org", 8080));

    let subdomains = HostRule::parse("*.example.org:8443").unwrap();
    assert!(subdomains.broad);
    assert!(subdomains.allows("a.b.EXAMPLE.ORG.", 8443));
    for host in [
        "example.org",
        "badexample.org",
        "x.example.org.evil.org",
        ".example.org",
    ] {
        assert!(!subdomains.allows(host, 8443), "{host}");
    }
    assert!(!subdomains.allows("a.example.org", 443));

    let any = HostRule::parse("*").unwrap();
    assert!(any.broad);
    assert!(any.allows("example.org", 443));
    assert!(!any.allows("192.0.2.1", 443));

    let v4 = HostRule::parse("192.0.2.1:8443").unwrap();
    assert!(v4.allows("192.0.2.1", 8443));
    assert!(!v4.allows("192.0.2.2", 8443));
    assert!(!v4.allows("192.0.2.1", 443));
    let v6 = HostRule::parse("[2001:db8::1]:8443").unwrap();
    assert!(v6.allows("2001:db8:0::1", 8443));
    assert!(!v6.allows("[2001:db8::2]", 8443));
    assert!(
        HostRule::parse("2001:db8::1")
            .unwrap()
            .allows("[2001:db8::1]", 443)
    );
}

#[test]
fn invalid_host_rules_name_the_invalid_entry() {
    for input in [
        "",
        "example .org",
        "https://example.org",
        "example.org:",
        ":443",
        "example.org:0",
        "example.org:65536",
        "example.org:+443",
        "a.*.org",
        "*.192.0.2.1",
        "example..org",
        "[example.org]",
        "192.0.2.1:443:80",
        "example.org\u{a0}",
    ] {
        assert_eq!(
            HostRule::parse(input).unwrap_err(),
            format!("invalid network entry {input:?}")
        );
    }
    assert!(Allowlist::new(&strings(&["example.org", ":443"])).is_err());
}

#[test]
fn internal_address_guard_requires_an_explicit_matching_literal() {
    let list = Allowlist::new(&strings(&[
        "*",
        "api.example.org",
        "localhost",
        "10.0.0.1",
        "[::1]",
    ]))
    .unwrap();
    assert!(list.allows("api.example.org", 443));
    for internal in [
        "127.0.0.1",
        "0.0.0.0",
        "0.255.255.255",
        "192.0.0.1",
        "192.0.0.255",
        "198.18.0.0",
        "198.19.255.255",
        "240.0.0.1",
        "255.255.255.255",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.255",
        "224.0.0.1",
        "::",
        "::1",
        "fc00::1",
        "fd00::1",
        "fe80::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
        "::192.0.2.1",
        "64:ff9b::169.254.169.254",
        "2002:7f00:1::1",
        "fec0::1",
        "64:ff9b:1::a9fe:a9fe",
        "feff::1",
    ] {
        let ip = internal.parse::<IpAddr>().unwrap();
        assert!(is_internal_address(ip), "{internal}");
        assert!(
            !list.allows_resolved("api.example.org", 443, ip),
            "{internal}"
        );
    }
    for public in [
        "1.0.0.1",
        "100.63.255.255",
        "100.128.0.0",
        "192.0.1.1",
        "192.0.2.1",
        "198.20.0.1",
        "2001:db8::1",
        "64:ff9b::192.0.2.1",
        "2002:c000:201::1",
    ] {
        let ip = public.parse().unwrap();
        assert!(!is_internal_address(ip), "{public}");
        assert!(list.allows_resolved("api.example.org", 443, ip), "{public}");
    }
    assert!(list.allows_resolved("LOCALHOST.", 443, "127.0.0.1".parse().unwrap()));
    assert!(!list.allows_resolved("localhost", 443, "10.0.0.1".parse().unwrap()));
    assert!(list.allows_resolved("10.0.0.1", 80, "10.0.0.1".parse().unwrap()));
    assert!(!list.allows_resolved("10.0.0.1", 80, "10.0.0.2".parse().unwrap()));
    assert!(!list.allows_resolved("10.0.0.1", 80, "192.0.2.1".parse().unwrap()));
    assert!(list.allows_resolved("::1", 443, "::1".parse().unwrap()));
}

#[test]
fn environment_keeps_only_base_and_declared_names() {
    let base = [
        "PATH",
        #[cfg(target_os = "macos")]
        "DEVELOPER_DIR",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "TERM",
        "TZ",
        "PWD",
        "LC_CTYPE",
        "__CF_USER_TEXT_ENCODING",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "NODE_EXTRA_CA_CERTS",
        "REQUESTS_CA_BUNDLE",
        "CURL_CA_BUNDLE",
        "CLAUDECODE",
        "AI_AGENT",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_MCP_SERVER_NAME",
        "CLAUDE_CODE_MCP_SERVER_URL",
        "CLAUDE_PLUGIN_ROOT",
        "CLAUDE_PLUGIN_DATA",
        "CLAUDE_PROJECT_DIR",
        "CLAUDE_ENV_FILE",
        "CLAUDE_PID",
        "PLUGIN_ROOT",
        "PLUGIN_DATA",
        "EXTRA",
    ];
    let rejected = [
        "TMPDIR",
        "TMPPREFIX",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "CLAUDE_CODE_CHILD_TOKEN",
        "CLAUDE_CODE_MCP_SERVER_URL_EXTRA",
        "CLAUDE_PLUGIN_OPTION_PRIVATE",
        "CODEX_HOME",
        "AWS_SECRET_ACCESS_KEY",
        "GITHUB_TOKEN",
        "LANGUAGE",
        "CLAUDE",
        "CODEX",
        "PLUGIN_ROOT_EXTRA",
        "LCALL",
        "path",
    ];
    let pairs = |names: &[&str]| -> Vec<(OsString, OsString)> {
        names
            .iter()
            .map(|&name| (name.into(), format!("value for {name}").into()))
            .collect()
    };
    assert_eq!(
        filter_env(
            pairs(&base).into_iter().chain(pairs(&rejected)),
            &strings(&["EXTRA", "TMPDIR", "TMPPREFIX"])
        ),
        pairs(&base)
    );
}

#[test]
fn proxy_environment_matches_the_proxy_listener() {
    assert_eq!(
        proxy_env(12345, "secret")
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>(),
        [
            "HTTP_PROXY=http://ks:secret@127.0.0.1:12345",
            "HTTPS_PROXY=http://ks:secret@127.0.0.1:12345",
            "ALL_PROXY=http://ks:secret@127.0.0.1:12345",
            "http_proxy=http://ks:secret@127.0.0.1:12345",
            "https_proxy=http://ks:secret@127.0.0.1:12345",
            "all_proxy=http://ks:secret@127.0.0.1:12345",
            "NODE_USE_ENV_PROXY=1"
        ]
    );
    assert_eq!(REMOVE_WITH_PROXY, ["NO_PROXY", "no_proxy"]);
}

#[test]
fn temp_overrides_use_the_private_state_directory() {
    let state_tmp = Path::new("/state/part temp");
    assert_eq!(
        temp_overrides(state_tmp),
        [
            ("TMPDIR".into(), state_tmp.as_os_str().to_owned()),
            ("TMPPREFIX".into(), state_tmp.join("zsh").into_os_string()),
        ]
    );
}

struct FakeResolver;

impl Resolver for FakeResolver {
    fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
        [
            ("/usr/bin/runner", "/opt/runner/bin/runner"),
            ("/bin/sh", "/bin/bash"),
            ("/work/project/tool", "/real/tools/tool"),
            ("/work/project/subdir/script", "/real/tools/tool"),
            (
                "/interpreters/python/bin/python",
                "/resolved/python/bin/python",
            ),
            ("/work/project/alias", "/real/data"),
            ("/work/project/root-tool", "/root-tool"),
            ("/opt/node/bin/node", "/users/local/runtime/bin/node"),
            ("/work/project/home-tool", "/users/local/bin/home-tool"),
            ("/work/project/parent-tool", "/users/bin/parent-tool"),
            ("/work/project/bin-tool", "/bin/bin-tool"),
            (
                "/packages/example/hooks/generated-link",
                "/packages/example/generated/start",
            ),
            ("/packages/example/hooks/outside-link", "/outside/start"),
            (
                "/work/project/cargo-tool",
                "/users/local/.cargo/bin/cargo-tool",
            ),
            (
                "/work/project/local-tool",
                "/users/local/.local/bin/local-tool",
            ),
            ("/work/project/brew-tool", "/opt/homebrew/bin/brew-tool"),
            ("/work/project/opt-tool", "/opt/bin/opt-tool"),
            (
                "/work/project/usr-local-tool",
                "/usr/local/bin/usr-local-tool",
            ),
        ]
        .into_iter()
        .find_map(|(alias, target)| (path == Path::new(alias)).then(|| target.into()))
    }

    fn which(&self, name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
        assert_eq!(path, Some(OsStr::new("test-path")));
        match name {
            "runner" => Some("/usr/bin/runner".into()),
            "bash" => Some("/bin/bash".into()),
            "dirname" => Some("/usr/bin/dirname".into()),
            "node" => Some("/opt/node/bin/node".into()),
            "bad-lookup" => Some("bin/bad".into()),
            "sh" => Some("/bin/sh".into()),
            name if name.contains('\\') => {
                // These spellings could match literal Unix filenames on PATH.
                Some("/unexpected/tools/git-bash".into())
            }
            _ => None,
        }
    }
}

fn context() -> Context {
    Context {
        home: "/users/local".into(),
        cwd: "/work/project".into(),
        plugin_dir: Some("/packages/example".into()),
        state_tmp: "/state/part-tmp".into(),
        path: Some("test-path".into()),
        developer_dir: None,
    }
}

#[test]
fn broad_install_prefixes_grant_only_the_bin_directory() {
    let table = PowerTable {
        exec: strings(&[
            "./brew-tool",
            "./cargo-tool",
            "./local-tool",
            "./opt-tool",
            "./usr-local-tool",
        ]),
        ..PowerTable::default()
    };
    let resolved = Policy::resolve_for_os(
        &table,
        "runner",
        &context(),
        &FakeResolver,
        vec![],
        Os::Other,
    )
    .unwrap();
    for path in [
        "/users/local/.cargo",
        "/users/local/.local",
        "/opt",
        "/opt/homebrew",
        "/usr/local",
    ] {
        assert!(!resolved.read.contains(&PathBuf::from(path)), "{path}");
        assert!(
            resolved.read.contains(&Path::new(path).join("bin")),
            "{path}"
        );
    }
}

#[test]
fn shebang_inference_only_considers_read_only_plugin_files() {
    use super::policy::can_infer_shebang;
    let resolver = FakeResolver;
    let plugin = Path::new("/packages/example");
    let cwd = plugin.join("working");
    let writes = [plugin.join("generated")];
    for (candidate, working_dir, allowed) in [
        (plugin.join("hooks/start"), cwd.as_path(), true),
        (plugin.join("generated/start"), cwd.as_path(), false),
        (plugin.join("hooks/generated-link"), cwd.as_path(), false),
        (plugin.join("hooks/outside-link"), cwd.as_path(), false),
        (cwd.join("start"), cwd.as_path(), false),
        (cwd.join("start"), plugin, true),
        (plugin.join("hooks/start"), plugin.parent().unwrap(), true),
        (PathBuf::from("/outside/start"), plugin, false),
    ] {
        assert_eq!(
            can_infer_shebang(&candidate, Some(plugin), working_dir, &writes, &resolver),
            allowed,
            "{candidate:?}"
        );
    }
    assert!(!can_infer_shebang(
        &plugin.join("hooks/start"),
        None,
        &cwd,
        &writes,
        &resolver
    ));
}

#[test]
#[cfg(target_os = "macos")]
fn developer_tools_select_the_first_usable_root() {
    use std::{fs, os::unix::fs::symlink};

    const CLT: &str = "/Library/Developer/CommandLineTools";
    const XCODE: &str = "/Applications/Xcode.app/Contents/Developer";
    const GIT: &str = "/usr/bin/git";

    struct Runtime<'a> {
        selection: &'a Path,
        clt: &'a Path,
        xcode: &'a Path,
    }

    impl Runtime<'_> {
        fn fixture_path(&self, path: &Path) -> PathBuf {
            match path.strip_prefix(CLT) {
                Ok(relative) => self.clt.join(relative),
                Err(_) => path
                    .strip_prefix(XCODE)
                    .map_or_else(|_| path.to_owned(), |relative| self.xcode.join(relative)),
            }
        }
    }

    impl Resolver for Runtime<'_> {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            (path == Path::new(GIT) || self.fixture_path(path).exists()).then(|| path.to_owned())
        }

        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }

        fn is_file(&self, path: &Path) -> bool {
            self.fixture_path(path).is_file()
        }

        fn is_regular_executable(&self, path: &Path) -> bool {
            path == Path::new(GIT) || self.is_file(path)
        }

        fn read_link(&self, path: &Path) -> Option<PathBuf> {
            assert_eq!(path, Path::new("/var/db/xcode_select_link"));
            fs::read_link(self.selection).ok()
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let selection = temp.path().join("xcode_select_link");
    let xcode_fixture = temp.path().join("Xcode.app/Contents/Developer");
    let xcode = PathBuf::from(XCODE);
    let clt = temp.path().join("CommandLineTools");
    symlink(&xcode, &selection).unwrap();
    fs::create_dir_all(clt.join("usr/bin")).unwrap();
    fs::write(clt.join("usr/bin/git"), "").unwrap();
    let runtime = Runtime {
        selection: &selection,
        clt: &clt,
        xcode: &xcode_fixture,
    };
    let resolve = |developer_dir| {
        let ctx = Context {
            developer_dir,
            ..context()
        };
        Policy::resolve_for_os(
            &PowerTable::default(),
            GIT,
            &ctx,
            &runtime,
            vec![],
            Os::Macos,
        )
        .unwrap()
    };
    let assert_root = |policy: Policy, chosen: &Path, skipped: &Path| {
        assert_eq!(policy.developer_dir.as_deref(), Some(chosen));
        assert!(policy.exec.contains(&chosen.join("usr/bin/git")));
        assert!(!policy.exec.contains(&skipped.join("usr/bin/git")));
        assert!(policy.read.contains(&chosen.join("usr/bin")));
        assert!(!policy.read.contains(&skipped.join("usr/bin")));
    };

    let clt_root = Path::new(CLT);
    assert_root(resolve(None), clt_root, &xcode);

    fs::create_dir_all(xcode_fixture.join("usr/bin")).unwrap();
    fs::write(xcode_fixture.join("usr/bin/git"), "").unwrap();
    assert_root(resolve(None), &xcode, clt_root);
    assert_root(resolve(Some(temp.path().join("missing"))), &xcode, clt_root);

    fs::remove_file(xcode_fixture.join("usr/bin/git")).unwrap();
    fs::write(xcode_fixture.join("usr/bin/xcrun"), "").unwrap();
    let xcrun_only = resolve(None);
    assert_eq!(xcrun_only.developer_dir.as_deref(), Some(xcode.as_path()));
    assert!(
        xcrun_only.exec.contains(&xcode.join("usr/bin/xcrun")),
        "the Apple shim must be able to run the selected xcrun"
    );
    assert!(xcrun_only.read.contains(&xcode.join("usr/bin")));

    fs::remove_file(xcode_fixture.join("usr/bin/xcrun")).unwrap();
    fs::remove_file(clt.join("usr/bin/git")).unwrap();
    let neither = resolve(None);
    assert!(neither.developer_dir.is_none());
    assert_eq!(neither.exec, [PathBuf::from(GIT)]);
    assert!(!neither.read.contains(&xcode.join("usr/bin")));
}

#[test]
#[cfg(unix)]
fn developer_grants_require_trusted_roots_and_contained_targets() {
    const ROOT: &str = "/Applications/Xcode.app/Contents/Developer";
    const CLT: &str = "/Library/Developer/CommandLineTools";
    const SCRATCH: &str = "/state/part-tmp/Developer";
    const OUTSIDE: &str = "/fixtures/standalone-tool";

    struct Runtime {
        selection: &'static str,
        redirect: Option<(&'static str, &'static str)>,
    }
    impl Resolver for Runtime {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            if let Some((from, to)) = self.redirect
                && path == Path::new(ROOT).join(from)
            {
                return Some(to.into());
            }
            Some(path.to_owned())
        }

        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }

        fn is_file(&self, path: &Path) -> bool {
            path.ends_with("libxcrun.dylib")
                || path.ends_with("xcrun")
                || path == Path::new(OUTSIDE)
        }

        fn is_regular_executable(&self, path: &Path) -> bool {
            path != Path::new("/usr/bin/python3")
        }

        fn read_link(&self, _: &Path) -> Option<PathBuf> {
            Some(self.selection.into())
        }
    }

    let resolve = |program, override_root, selection, redirect, protected| {
        let table = PowerTable::canonical(&[], &strings(protected), &[], &[], &[]);
        let ctx = Context {
            developer_dir: Some(PathBuf::from(override_root)),
            ..context()
        };
        Policy::resolve_for_os(
            &table,
            program,
            &ctx,
            &Runtime {
                selection,
                redirect,
            },
            vec![],
            Os::Macos,
        )
        .unwrap()
    };

    let ignored = resolve("/usr/bin/git", SCRATCH, ROOT, None, &[]);
    assert_eq!(ignored.developer_dir.as_deref(), Some(Path::new(ROOT)));
    let ignored = resolve("/usr/bin/git", SCRATCH, SCRATCH, None, &[]);
    assert_eq!(ignored.developer_dir.as_deref(), Some(Path::new(CLT)));

    for program in ["/usr/bin/env", "/usr/bin/python3"] {
        let policy = resolve(program, ROOT, ROOT, None, &[]);
        assert_eq!(policy.exec, [PathBuf::from(program)]);
        assert!(policy.developer_dir.is_none());
        assert!(!policy.read.contains(&PathBuf::from(CLT)));
    }

    for path in [
        "usr/bin",
        "usr/bin/git",
        "usr/bin/xcrun",
        "usr/bin/xcodebuild",
        "usr/lib/libxcrun.dylib",
    ] {
        let policy = resolve("/usr/bin/git", ROOT, ROOT, Some((path, OUTSIDE)), &[]);
        for grants in [&policy.exec, &policy.read, &policy.read_files] {
            assert!(
                !grants.contains(&PathBuf::from(OUTSIDE)),
                "resolved {path} outside the developer root"
            );
        }
    }

    let policy = resolve("/usr/bin/git", ROOT, ROOT, None, &[ROOT]);
    assert_eq!(policy.developer_dir.as_deref(), Some(Path::new(CLT)));
    let policy = resolve(
        "/usr/bin/git",
        ROOT,
        ROOT,
        None,
        &["/Applications/Xcode.app/Contents/Developer/usr/bin/git"],
    );
    assert!(!policy.exec.contains(&Path::new(ROOT).join("usr/bin/git")));
}

#[test]
#[cfg(unix)]
fn apple_shims_can_read_bundled_xcrun_library_without_an_xcrun_executable() {
    const ROOT: &str = "/Applications/Xcode_26.6.app/Contents/Developer";
    const BIN: &str = "/Applications/Xcode_26.6.app/Contents/Developer/usr/bin";
    const GIT: &str = "/Applications/Xcode_26.6.app/Contents/Developer/usr/bin/git";
    const LIB: &str = "/Applications/Xcode_26.6.app/Contents/Developer/usr/lib/libxcrun.dylib";
    const BUILD: &str = "/Applications/Xcode_26.6.app/Contents/Developer/usr/bin/xcodebuild";
    const SHARED: &str = "/Applications/Xcode_26.6.app/Contents/SharedFrameworks";
    const SYSTEM: &str = "/Applications/Xcode_26.6.app/Contents/SystemFrameworks";
    const PLUGINS: &str = "/Applications/Xcode_26.6.app/Contents/PlugIns";
    const PLATFORMS: &str = "/Applications/Xcode_26.6.app/Contents/Developer/Platforms";
    const TOOLCHAINS: &str = "/Applications/Xcode_26.6.app/Contents/Developer/Toolchains";
    const INFO: &str = "/Applications/Xcode_26.6.app/Contents/Info.plist";
    const VERSION: &str = "/Applications/Xcode_26.6.app/Contents/version.plist";
    const LICENSE: &str = "/Applications/Xcode_26.6.app/Contents/Resources/LicenseInfo.plist";
    const PREFS: &str = "/Library/Preferences/com.apple.dt.Xcode.plist";
    const GIT_CONFIG: &str =
        "/Applications/Xcode_26.6.app/Contents/Developer/usr/share/git-core/gitconfig";

    struct Runtime;
    impl Resolver for Runtime {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            [
                ROOT,
                BIN,
                GIT,
                LIB,
                BUILD,
                SHARED,
                SYSTEM,
                PLUGINS,
                PLATFORMS,
                TOOLCHAINS,
                "/usr/bin/git",
            ]
            .contains(&path.to_str()?)
            .then(|| path.to_owned())
        }

        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }

        fn is_file(&self, path: &Path) -> bool {
            path == Path::new(LIB)
        }

        fn is_regular_executable(&self, path: &Path) -> bool {
            [Path::new(GIT), Path::new(BUILD), Path::new("/usr/bin/git")].contains(&path)
        }

        fn read_link(&self, _: &Path) -> Option<PathBuf> {
            Some(ROOT.into())
        }
    }

    let resolved = Policy::resolve_for_os(
        &PowerTable::default(),
        "/usr/bin/git",
        &context(),
        &Runtime,
        vec![],
        Os::Macos,
    )
    .unwrap();
    assert_eq!(resolved.developer_dir.as_deref(), Some(Path::new(ROOT)));
    assert!(resolved.exec.contains(&PathBuf::from(GIT)));
    assert!(resolved.exec.contains(&PathBuf::from(BUILD)));
    assert!(resolved.exec.contains(&PathBuf::from("/bin/sh")));
    assert!(resolved.exec.contains(&PathBuf::from("/bin/bash")));
    assert!(resolved.read.contains(&PathBuf::from(SHARED)));
    assert!(resolved.read.contains(&PathBuf::from(SYSTEM)));
    assert!(resolved.read.contains(&PathBuf::from(PLUGINS)));
    assert!(resolved.read.contains(&PathBuf::from(PLATFORMS)));
    assert!(resolved.read.contains(&PathBuf::from(TOOLCHAINS)));
    assert!(!resolved.exec.contains(&PathBuf::from(LIB)));
    assert!(
        !resolved
            .read
            .iter()
            .any(|dir| Path::new(LIB).starts_with(dir))
    );
    let profile = profile(&resolved, None);
    assert!(
        profile
            .params
            .iter()
            .any(|(name, path)| name.starts_with('C') && path == ROOT)
    );
    for path in [LIB, INFO, VERSION, LICENSE, PREFS, GIT_CONFIG] {
        let (parameter, _) = profile
            .params
            .iter()
            .find(|(parameter, value)| parameter.starts_with('F') && value == path)
            .unwrap_or_else(|| panic!("missing literal read for {path}"));
        assert!(profile.text.contains(&format!(
            "(allow file-read* (literal (param \"{parameter}\")))"
        )));
    }
}

#[test]
#[cfg(unix)]
fn apple_shim_grants_use_canonical_developer_paths() {
    const ALIAS: &str = "/Applications/Xcode.app/Contents/Developer";
    const ROOT: &str = "/Applications/Xcode_16.4.app/Contents/Developer";
    const BIN: &str = "/Applications/Xcode_16.4.app/Contents/Developer/Tools/bin";
    const TOOLCHAIN: &str = "/Applications/Xcode_16.4.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin";

    struct Runtime;
    impl Resolver for Runtime {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            let path = path.strip_prefix(ALIAS).map_or_else(
                |_| path.to_owned(),
                |relative| Path::new(ROOT).join(relative),
            );
            let root_bin = Path::new(ROOT).join("usr/bin");
            if path == root_bin {
                return Some(BIN.into());
            }
            if path == root_bin.join("git") || path == Path::new(BIN).join("git") {
                return Some(Path::new(TOOLCHAIN).join("git"));
            }
            (path == Path::new(ROOT) || path == Path::new("/usr/bin/git")).then_some(path)
        }

        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }

        fn is_regular_executable(&self, path: &Path) -> bool {
            path == Path::new(TOOLCHAIN).join("git") || path == Path::new("/usr/bin/git")
        }

        fn read_link(&self, path: &Path) -> Option<PathBuf> {
            assert_eq!(path, Path::new("/var/db/xcode_select_link"));
            Some(ALIAS.into())
        }
    }

    let resolved = Policy::resolve_for_os(
        &PowerTable::default(),
        "/usr/bin/git",
        &context(),
        &Runtime,
        vec![],
        Os::Macos,
    )
    .unwrap();
    assert_eq!(resolved.developer_dir.as_deref(), Some(Path::new(ROOT)));
    assert!(resolved.exec.contains(&Path::new(TOOLCHAIN).join("git")));
    let seatbelt = profile(&resolved, None);
    for path in [BIN, TOOLCHAIN] {
        let (param, _) = seatbelt
            .params
            .iter()
            .find(|(param, value)| param.starts_with('R') && value == path)
            .unwrap_or_else(|| panic!("missing read grant for {path}"));
        assert!(
            seatbelt
                .text
                .contains(&format!("(allow file-read* (subpath (param \"{param}\")))"))
        );
    }
}

#[test]
#[cfg(target_os = "macos")]
fn macos_runtime_helpers_use_exact_exec_and_config_rules() {
    const APP: &str = "/Applications/Selected.app/Contents/Developer/Library/Frameworks/Python3.framework/Versions/3/Resources/Python.app/Contents/MacOS/Python";
    const RESOURCES: &str = "/Applications/Selected.app/Contents/Developer/Library/Frameworks/Python3.framework/Versions/3/Resources";
    const PYTHON: &str = "/Applications/Selected.app/Contents/Developer/Library/Frameworks/Python3.framework/Versions/3/bin/python3";
    const CONFIG: &str = "/opt/homebrew/etc/openssl@4/openssl.cnf";
    const OVERRIDE_PYTHON: &str = "/Applications/Alternate.app/Contents/Developer/usr/bin/python3";

    struct Runtime(std::cell::Cell<usize>);
    impl Resolver for Runtime {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            match path.to_str()? {
                "/Applications/Selected.app/Contents/Developer/usr/bin/python3" => {
                    Some(PYTHON.into())
                }
                "/usr/bin/python3"
                | "/Applications/Selected.app/Contents/Developer"
                | "/Applications/Selected.app/Contents/Developer/usr/bin"
                | "/Applications/Alternate.app/Contents/Developer"
                | "/Applications/Alternate.app/Contents/Developer/usr/bin"
                | APP
                | CONFIG
                | OVERRIDE_PYTHON => Some(path.to_owned()),
                _ => None,
            }
        }
        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }
        fn children(&self, path: &Path) -> Vec<PathBuf> {
            if path == Path::new("/opt/homebrew/etc") {
                vec![
                    "/opt/homebrew/etc/openssl@4".into(),
                    "/opt/homebrew/etc/unrelated".into(),
                ]
            } else if path == Path::new(RESOURCES) {
                vec![Path::new(RESOURCES).join("Python.app")]
            } else if path == Path::new(APP).parent().unwrap() {
                vec![APP.into(), path.join("data-file")]
            } else {
                Vec::new()
            }
        }
        fn is_file(&self, path: &Path) -> bool {
            path.file_name() == Some(OsStr::new("openssl.cnf"))
        }
        fn is_regular_executable(&self, path: &Path) -> bool {
            [PYTHON, APP, OVERRIDE_PYTHON, "/usr/bin/python3"]
                .iter()
                .any(|tool| path == Path::new(tool))
        }
        fn read_link(&self, path: &Path) -> Option<PathBuf> {
            assert_eq!(path, Path::new("/var/db/xcode_select_link"));
            self.0.set(self.0.get() + 1);
            Some("/Applications/Selected.app/Contents/Developer".into())
        }
    }
    let runtime = Runtime(std::cell::Cell::new(0));
    let mut ctx = context();
    let resolved = Policy::resolve_for_os(
        &PowerTable::default(),
        "/usr/bin/python3",
        &ctx,
        &runtime,
        vec![],
        Os::Macos,
    )
    .unwrap();
    assert_eq!(
        resolved.exec,
        [APP, PYTHON, "/usr/bin/python3"].map(PathBuf::from)
    );
    assert_eq!(resolved.read_files, [PathBuf::from(CONFIG)]);
    assert!(
        !resolved
            .read
            .contains(&Path::new(CONFIG).parent().unwrap().to_owned())
    );
    let seatbelt = profile(&resolved, None);
    assert!(
        seatbelt
            .text
            .contains("(allow file-read* (literal (param \"F0\")))")
    );
    assert!(seatbelt.params.contains(&("F0".into(), CONFIG.into())));
    assert_eq!(runtime.0.get(), 1);

    for developer_dir in [
        "/Applications/Alternate.app",
        "/Applications/Alternate.app/Contents/Developer",
    ] {
        ctx.developer_dir = Some(developer_dir.into());
        let override_policy = Policy::resolve_for_os(
            &PowerTable::default(),
            "/usr/bin/python3",
            &ctx,
            &runtime,
            vec![],
            Os::Macos,
        )
        .unwrap();
        assert_eq!(
            override_policy.exec,
            [OVERRIDE_PYTHON, "/usr/bin/python3"].map(PathBuf::from)
        );
        assert_eq!(
            runtime.0.get(),
            1,
            "the override bypasses the selection link"
        );
    }
}

#[test]
fn policy_resolves_paths_and_limits_implicit_install_reads() {
    let table = PowerTable::canonical(
        &strings(&["./alias", "./alias/.", ".", "~/input", "/outside//read/."]),
        &strings(&["./out", "./out/"]),
        &strings(&["example.org"]),
        &strings(&["EXTRA"]),
        &strings(&[
            "./tool",
            "node",
            "./home-tool",
            "./parent-tool",
            "./root-tool",
            "./bin-tool",
        ]),
    );
    let result = Policy::resolve_for_os(
        &table,
        "runner",
        &context(),
        &FakeResolver,
        vec![],
        Os::Linux,
    )
    .unwrap();
    assert_eq!(
        result.read,
        [
            "/bin",
            "/dev/null",
            "/dev/urandom",
            "/etc/gai.conf",
            "/etc/gitconfig",
            "/etc/group",
            "/etc/host.conf",
            "/etc/hosts",
            "/etc/ld.so.cache",
            "/etc/ld.so.preload",
            "/etc/localtime",
            "/etc/nsswitch.conf",
            "/etc/passwd",
            "/etc/pki/ca-trust/extracted",
            "/etc/pki/tls/certs",
            "/etc/pki/tls/openssl.cnf",
            "/etc/resolv.conf",
            "/etc/ssl/certs",
            "/etc/ssl/openssl.cnf",
            "/lib",
            "/lib32",
            "/lib64",
            "/libx32",
            "/opt/runner",
            "/outside/read",
            "/packages/example",
            "/proc/self",
            "/real/data",
            "/real/tools",
            "/sbin",
            "/state/part-tmp",
            "/users/local/input",
            "/users/local/runtime/bin",
            "/usr",
            "/work/project",
            "/work/project/out",
        ]
        .map(PathBuf::from)
    );
    assert_eq!(
        result.write,
        ["/dev/null", "/state/part-tmp", "/work/project/out"].map(PathBuf::from)
    );
    assert_eq!(
        result.exec,
        [
            "/bin/bin-tool",
            "/opt/runner/bin/runner",
            "/real/tools/tool",
            "/root-tool",
            "/users/bin/parent-tool",
            "/users/local/bin/home-tool",
            "/users/local/runtime/bin/node",
        ]
        .map(PathBuf::from)
    );
    assert_eq!(result.hosts, ["example.org"]);
    assert_eq!(result.env, ["EXTRA"]);
    assert!(result.proxy);
}

#[test]
fn policy_selects_the_macos_runtime_and_expands_bare_home() {
    let table = PowerTable::canonical(&strings(&["~"]), &[], &[], &[], &[]);
    let result = Policy::resolve_for_os(
        &table,
        "runner",
        &context(),
        &FakeResolver,
        vec![],
        Os::Macos,
    )
    .unwrap();
    assert_eq!(
        result.read,
        [
            "/Library/Apple",
            "/Library/Preferences/Logging",
            "/System",
            "/bin",
            "/etc",
            "/opt/homebrew/Cellar",
            "/opt/homebrew/bin",
            "/opt/homebrew/lib",
            "/opt/homebrew/opt",
            "/opt/runner",
            "/packages/example",
            "/private/etc",
            "/private/var/db/dyld",
            "/private/var/db/timezone",
            "/private/var/select",
            "/sbin",
            "/state/part-tmp",
            "/users/local",
            "/usr",
        ]
        .map(PathBuf::from)
    );
    assert_eq!(result.write, [PathBuf::from("/state/part-tmp")]);
    assert!(result.developer_dir.is_none());
    assert!(!result.proxy);
}

#[test]
fn additional_executables_and_shell_variants_are_granted() {
    let table = PowerTable::default();
    let extra_exec = vec!["/interpreters/python/bin/python".into()];
    let macos = Policy::resolve_for_os(
        &table,
        "sh",
        &context(),
        &FakeResolver,
        extra_exec.clone(),
        Os::Macos,
    )
    .unwrap();
    let linux = Policy::resolve_for_os(
        &table,
        "sh",
        &context(),
        &FakeResolver,
        extra_exec,
        Os::Linux,
    )
    .unwrap();
    assert_eq!(
        macos.exec,
        ["/bin/bash", "/bin/sh", "/resolved/python/bin/python"].map(PathBuf::from),
    );
    assert_eq!(
        linux.exec,
        ["/bin/bash", "/resolved/python/bin/python"].map(PathBuf::from),
    );
    assert!(macos.read.contains(&PathBuf::from("/resolved/python")));
    let declared = PowerTable::canonical(&[], &[], &[], &[], &strings(&["/bin/sh"]));
    let macos = Policy::resolve_for_os(
        &declared,
        "runner",
        &context(),
        &FakeResolver,
        vec![],
        Os::Macos,
    )
    .unwrap();
    assert_eq!(
        macos.exec,
        ["/bin/bash", "/bin/sh", "/opt/runner/bin/runner"].map(PathBuf::from)
    );
}

#[test]
fn expanded_paths_keep_their_base_with_repeated_separators() {
    let table = PowerTable::canonical(&[], &strings(&[".//out", "~//out"]), &[], &[], &[]);
    let result = Policy::resolve_for_os(
        &table,
        "runner",
        &context(),
        &FakeResolver,
        vec![],
        Os::Other,
    )
    .unwrap();
    assert_eq!(
        result.write,
        ["/state/part-tmp", "/users/local/out", "/work/project/out"].map(PathBuf::from),
    );
}

#[test]
fn missing_paths_are_rooted_at_the_canonical_existing_ancestor() {
    let table = PowerTable::canonical(
        &strings(&["./alias/missing/read"]),
        &strings(&["./alias/missing/write"]),
        &[],
        &[],
        &[],
    );
    let result = Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![]).unwrap();
    assert!(
        result
            .read
            .contains(&PathBuf::from("/real/data/missing/read"))
    );
    assert!(
        result
            .read
            .contains(&PathBuf::from("/real/data/missing/write"))
    );
    assert!(
        result
            .write
            .contains(&PathBuf::from("/real/data/missing/write"))
    );
}

#[test]
fn policy_rejects_invalid_paths_and_names_missing_executables() {
    for input in ["./a/../b", "/a/../b", "~/../x", "relative/path", "~other/x"] {
        let table = PowerTable::canonical(&strings(&[input]), &[], &[], &[], &[]);
        assert_eq!(
            Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![])
                .unwrap_err()
                .to_string(),
            format!("invalid sandbox path {input:?}"),
        );
    }
    let table = PowerTable::default();
    for input in ["missing", "./missing", "/missing"] {
        assert_eq!(
            Policy::resolve(&table, input, &context(), &FakeResolver, vec![])
                .unwrap_err()
                .to_string(),
            format!("sandbox executable {input:?} was not found"),
        );
    }
    let baseline = Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![]).unwrap();
    let table = PowerTable::canonical(
        &[],
        &[],
        &[],
        &[],
        &strings(&["another-missing", "/missing/program", "./missing"]),
    );
    assert_eq!(
        Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![]).unwrap(),
        baseline,
    );
    for input in ["./a/../b", "/a/../b", "~/../x", "relative/path", "/a/\0"] {
        let table = PowerTable::canonical(&[], &[], &[], &[], &strings(&[input]));
        assert_eq!(
            Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![])
                .unwrap_err()
                .to_string(),
            format!("invalid sandbox path {input:?}"),
        );
    }
    for input in ["bad-lookup", "..", "bad\0name"] {
        let table = PowerTable::canonical(&[], &[], &[], &[], &strings(&[input]));
        assert_eq!(
            Policy::resolve(&table, "runner", &context(), &FakeResolver, vec![])
                .unwrap_err()
                .to_string(),
            format!("invalid sandbox command {input:?}"),
        );
    }
}

#[test]
fn policy_grants_only_available_programs_from_a_cross_platform_declaration() {
    let table = PowerTable {
        exec: strings(&[
            r"C:\Program Files (x86)\Git\bin\bash.exe",
            r"C:\Program Files\Git\bin\bash.exe",
            "bash",
            "dirname",
            "where",
        ]),
        ..PowerTable::default()
    };
    for os in [Os::Linux, Os::Macos] {
        let resolve = |table: &PowerTable| {
            Policy::resolve_for_os(table, "runner", &context(), &FakeResolver, vec![], os)
        };
        let mut expected = resolve(&PowerTable::default()).unwrap();
        expected.exec = ["/bin/bash", "/opt/runner/bin/runner", "/usr/bin/dirname"]
            .map(PathBuf::from)
            .into();
        if os == Os::Macos {
            expected.exec.insert(1, "/bin/sh".into());
        }
        assert_eq!(resolve(&table).unwrap(), expected);

        let foreign = PowerTable {
            exec: strings(&["C:/Program Files/Git/bin/bash.exe"]),
            ..PowerTable::default()
        };
        assert_eq!(
            resolve(&foreign).unwrap(),
            resolve(&PowerTable::default()).unwrap()
        );
        for input in [
            r"C:\bin\..\bash.exe",
            "C:/bin/\0bash.exe",
            r"relative/path\bash.exe",
        ] {
            let table = PowerTable {
                exec: strings(&[input]),
                ..PowerTable::default()
            };
            assert_eq!(
                resolve(&table).unwrap_err().to_string(),
                format!("invalid sandbox path {input:?}"),
            );
        }
    }

    let missing_shell = PowerTable {
        exec: strings(&["/bin/bash"]),
        ..PowerTable::default()
    };
    let resolve = |table: &PowerTable| {
        Policy::resolve_for_os(
            table,
            "runner",
            &context(),
            &FakeResolver,
            vec![],
            Os::Macos,
        )
    };
    assert_eq!(
        resolve(&missing_shell).unwrap(),
        resolve(&PowerTable::default()).unwrap()
    );
}

#[test]
fn a_bare_shell_name_missing_from_path_adds_no_shell_grants() {
    struct NoBash;
    impl Resolver for NoBash {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            FakeResolver.canonicalize(path)
        }
        fn which(&self, name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
            (name != "bash").then(|| FakeResolver.which(name, path))?
        }
    }

    let table = PowerTable {
        exec: strings(&["bash"]),
        ..PowerTable::default()
    };
    for os in [Os::Linux, Os::Macos] {
        let resolve = |table: &PowerTable| {
            Policy::resolve_for_os(table, "runner", &context(), &NoBash, vec![], os)
        };
        let policy = resolve(&table).unwrap();
        assert_eq!(policy, resolve(&PowerTable::default()).unwrap());
        assert!(!policy.exec.contains(&PathBuf::from("/bin/bash")));
        assert!(!policy.exec.contains(&PathBuf::from("/bin/sh")));
    }
}

const PROFILE_PREFIX: &str = concat!(
    "(version 1)\n",
    "(deny default)\n",
    "(allow process-exec (literal (param \"X0\")))\n",
    "(allow process-fork)\n",
    "(allow signal (target self))\n",
    "(allow sysctl-read)\n",
    "(allow mach-lookup\n",
    "  (global-name \"com.apple.system.opendirectoryd.libinfo\")\n",
    "  (global-name \"com.apple.logd\")\n",
    "  (global-name \"com.apple.system.notification_center\")\n",
    "  (global-name \"com.apple.trustd.agent\")\n",
    "  (global-name \"com.apple.SecurityServer\"))\n",
    "(allow ipc-posix-shm-read-data)\n",
    "(allow file-read* (subpath (param \"R0\")))\n",
    "(allow file-read* (literal (param \"R1\")))\n",
    "(allow file-read* (literal (param \"R2\")))\n",
    "(allow file-read* (literal (param \"R3\")))\n",
    "(allow file-write* (subpath (param \"W0\")))\n",
    "(allow file-write* (literal (param \"W1\")))\n",
    "(allow file-write* (literal (param \"W2\")))\n",
    "(allow file-read-metadata file-write-data ",
    "(require-all (vnode-type DIRECTORY) (literal \"/private/tmp\")))\n",
    "(allow file-read* file-write-create file-write-data file-write-unlink ",
    "(regex #\"^/private/tmp/sh-thd-[0-9]+$\"))\n",
    "(allow file-read-data (literal \"/\"))\n",
    "(allow file-read-metadata (literal \"/tmp\"))\n",
    "(allow file-read-metadata (literal \"/var\"))\n",
    "(allow file-read-metadata (literal (param \"M0\")))\n",
    "(allow file-read-metadata (literal (param \"M1\")))\n",
    "(allow file-read-metadata (literal (param \"M2\")))\n",
    "(allow file-read-metadata (literal (param \"M3\")))\n",
    "(allow file-read-metadata (literal (param \"M4\")))\n",
);

fn sample_policy(read: &str) -> Policy {
    Policy {
        read: vec![read.into()],
        read_files: Vec::new(),
        read_directories: Vec::new(),
        write: vec!["/write/out".into()],
        exec: vec!["/bin/runner".into()],
        hosts: Vec::new(),
        env: Vec::new(),
        proxy: false,
        developer_dir: None,
    }
}

#[test]
fn seatbelt_profile_denies_network_without_a_proxy() {
    let profile = profile(&sample_policy("/tree/read"), None);
    assert_eq!(profile.text, format!("{PROFILE_PREFIX}(deny network*)\n"));
    assert_eq!(
        profile.params,
        [
            ("X0", "/bin/runner"),
            ("R0", "/tree/read"),
            ("R1", "/dev/null"),
            ("R2", "/dev/zero"),
            ("R3", "/dev/urandom"),
            ("W0", "/write/out"),
            ("W1", "/dev/null"),
            ("W2", "/dev/dtracehelper"),
            ("M0", "/"),
            ("M1", "/bin"),
            ("M2", "/dev"),
            ("M3", "/tree"),
            ("M4", "/write"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
}

#[test]
fn seatbelt_profile_allows_only_the_proxy_port() {
    let mut policy = sample_policy("/tree/read");
    policy.hosts = strings(&["example.org"]);
    policy.proxy = true;
    assert_eq!(
        profile(&policy, Some(12345)).text,
        format!("{PROFILE_PREFIX}(allow network-outbound (remote ip \"localhost:12345\"))\n"),
    );
}

#[test]
fn seatbelt_paths_are_parameters_and_argv_is_preserved() {
    let path = "/tree/read\" (quoted)";
    let profile = profile(&sample_policy(path), None);
    assert_eq!(profile.text, format!("{PROFILE_PREFIX}(deny network*)\n"));
    assert_eq!(profile.params[1], ("R0".into(), path.into()));
    assert_eq!(SANDBOX_EXEC, "/usr/bin/sandbox-exec");
    assert_eq!(
        sandbox_exec_args(&profile, &["/bin/runner".into(), "two words".into()]),
        [
            "-D",
            "X0=/bin/runner",
            "-D",
            "R0=/tree/read\" (quoted)",
            "-D",
            "R1=/dev/null",
            "-D",
            "R2=/dev/zero",
            "-D",
            "R3=/dev/urandom",
            "-D",
            "W0=/write/out",
            "-D",
            "W1=/dev/null",
            "-D",
            "W2=/dev/dtracehelper",
            "-D",
            "M0=/",
            "-D",
            "M1=/bin",
            "-D",
            "M2=/dev",
            "-D",
            "M3=/tree",
            "-D",
            "M4=/write",
            "-p",
            &profile.text,
            "/bin/runner",
            "two words"
        ]
        .map(OsString::from),
    );
}

#[test]
fn seatbelt_permits_dyld_to_read_root_data() {
    assert!(
        profile(&sample_policy("/tree/read"), None)
            .text
            .lines()
            .any(|line| line == "(allow file-read-data (literal \"/\"))")
    );
}

#[test]
fn seatbelt_permits_metadata_for_system_path_aliases() {
    let profile = profile(&sample_policy("/tree/read"), None);
    for alias in ["/tmp", "/var"] {
        let expected = format!("(allow file-read-metadata (literal \"{alias}\"))");
        assert!(profile.text.lines().any(|line| line == expected), "{alias}");
    }
}

#[test]
fn original_commands_are_normalized_without_declaration_rules() {
    let table = PowerTable::default();
    let result = Policy::resolve(&table, "subdir/./script", &context(), &FakeResolver, vec![]);
    assert_eq!(result.unwrap().exec, [PathBuf::from("/real/tools/tool")]);
}

#[test]
fn unsafe_original_commands_and_unrooted_lookups_name_the_command() {
    for command in ["subdir/../tool", "/work/../tool", "bad-lookup"] {
        let error = Policy::resolve(
            &PowerTable::default(),
            command,
            &context(),
            &FakeResolver,
            vec![],
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("invalid sandbox command {command:?}")
        );
    }
}

#[test]
fn context_paths_must_be_rooted() {
    for select in [
        (|ctx: &mut Context| &mut ctx.home) as fn(&mut Context) -> &mut PathBuf,
        |ctx| &mut ctx.cwd,
        |ctx| ctx.plugin_dir.as_mut().unwrap(),
        |ctx| &mut ctx.state_tmp,
    ] {
        let mut ctx = context();
        *select(&mut ctx) = "relative".into();
        let result = Policy::resolve(
            &PowerTable::default(),
            "runner",
            &ctx,
            &FakeResolver,
            vec![],
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "invalid sandbox path \"relative\""
        );
    }
}

#[test]
fn extra_executable_paths_reject_relative_and_parent_components() {
    for path in ["bin/tool", "/bin/../tool"] {
        let result = Policy::resolve(
            &PowerTable::default(),
            "runner",
            &context(),
            &FakeResolver,
            vec![path.into()],
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            format!("invalid sandbox path {path:?}")
        );
    }
}

#[cfg(unix)]
#[test]
fn policy_rejects_non_utf8_paths() {
    use super::policy::PolicyError;
    use std::os::unix::ffi::OsStringExt;

    let invalid = PathBuf::from(OsString::from_vec(b"/bad\xff".to_vec()));
    let mut ctx = context();
    ctx.state_tmp = invalid.clone();
    for result in [
        Policy::resolve(
            &PowerTable::default(),
            "runner",
            &ctx,
            &FakeResolver,
            vec![],
        ),
        Policy::resolve(
            &PowerTable::default(),
            "runner",
            &context(),
            &FakeResolver,
            vec![invalid],
        ),
    ] {
        assert!(matches!(result, Err(PolicyError::InvalidPath(_))));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn seatbelt_macos_smoke() {
    use std::process::Command;

    if !Path::new(SANDBOX_EXEC).is_file() {
        assert_ne!(
            std::env::var("KS_REQUIRE_SANDBOX").as_deref(),
            Ok("1"),
            "{SANDBOX_EXEC} is required"
        );
        eprintln!("Skipping Seatbelt smoke test because {SANDBOX_EXEC} is missing");
        return;
    }

    struct TestResolver;

    impl Resolver for TestResolver {
        fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
            path.canonicalize().ok()
        }

        fn which(&self, _: &str, _: Option<&OsStr>) -> Option<PathBuf> {
            None
        }
    }

    let scratch = tempfile::tempdir_in("/tmp").unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let read = root.join("read");
    let write = root.join("write");
    let temp = root.join("temp");
    let outside = root.join("outside.txt");
    for directory in [&read, &write, &temp] {
        std::fs::create_dir(directory).unwrap();
    }
    std::fs::write(&outside, "outside\n").unwrap();
    let ctx = Context {
        home: root.clone(),
        cwd: read.clone(),
        plugin_dir: Some(read.clone()),
        state_tmp: temp,
        path: None,
        developer_dir: None,
    };
    let launch = |program: &str, args: &[&OsStr], programs: &[&str]| {
        let table = PowerTable::canonical(
            &[],
            &[write.to_str().unwrap().into()],
            &[],
            &[],
            &strings(programs),
        );
        let resolved = Policy::resolve(&table, program, &ctx, &TestResolver, vec![]).unwrap();
        let profile = profile(&resolved, None);
        let argv: Vec<_> = std::iter::once(OsStr::new(program))
            .chain(args.iter().copied())
            .map(OsStr::to_owned)
            .collect();
        Command::new(SANDBOX_EXEC)
            .args(sandbox_exec_args(&profile, &argv))
            .env_clear()
            .env("HOME", &ctx.home)
            .envs(temp_overrides(&ctx.state_tmp))
            .current_dir(&ctx.cwd)
            .output()
            .unwrap()
    };

    let output = launch("/usr/bin/true", &[], &[]);
    assert!(output.status.success(), "{output:?}");
    let created = write.join("created");
    let run_shell = |script: &str, path: &Path, programs: &[&str]| {
        launch(
            "/bin/sh",
            &[
                OsStr::new("-c"),
                OsStr::new(script),
                OsStr::new("sh"),
                path.as_os_str(),
            ],
            programs,
        )
    };
    let output = run_shell(
        "/usr/bin/true && /usr/bin/touch \"$1\"",
        &created,
        &["/usr/bin/true", "/usr/bin/touch"],
    );
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert!(created.is_file());
    let read_attempt = run_shell("read -r line < \"$1\"", &outside, &[]);
    assert!(!read_attempt.status.success(), "{read_attempt:?}");
    let forbidden_write = read.join("forbidden");
    let write_attempt = run_shell(
        "/usr/bin/touch \"$1\"",
        &forbidden_write,
        &["/usr/bin/touch"],
    );
    assert!(!write_attempt.status.success(), "{write_attempt:?}");
    assert!(!forbidden_write.exists());
    let exec_attempt = run_shell("/bin/date", &root, &[]);
    assert!(!exec_attempt.status.success(), "{exec_attempt:?}");
}

#[test]
fn sandbox_state_reports_limits_for_the_actual_declaration() {
    use super::part::{Launch, Run, state};
    use crate::powers::PowerTable;
    use serde_json::json;

    let mac = Capability {
        os: Os::Macos,
        landlock_abi: None,
        sandbox_exec: true,
    };
    let linux = |abi| Capability {
        os: Os::Linux,
        landlock_abi: abi,
        sandbox_exec: false,
    };
    let empty = PowerTable::default();
    let connected = PowerTable {
        net: vec!["example.org".into()],
        ..PowerTable::default()
    };
    let render = |capability, run, launch, table| {
        serde_json::to_value(state(capability, run, launch, table)).unwrap()
    };
    assert_eq!(
        render(mac, Run::On, Launch::Command, Some(&empty)),
        json!({"mode": "enforced", "not_enforced": [], "reason": null})
    );
    assert_eq!(
        render(linux(Some(4)), Run::On, Launch::Command, Some(&empty)),
        json!({"mode": "partial", "not_enforced": ["udp", "unix_sockets", "exec_ceiling"], "reason": null})
    );
    assert_eq!(
        render(linux(Some(2)), Run::On, Launch::Command, Some(&connected)),
        json!({"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "truncate", "exec_ceiling"], "reason": "linux_host_allowlist"})
    );
    assert_eq!(
        render(linux(None), Run::On, Launch::Command, Some(&empty)),
        json!({"mode": "none", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_landlock"})
    );
    assert_eq!(
        render(mac, Run::Off, Launch::Command, Some(&empty))["reason"],
        "disabled"
    );
    assert_eq!(
        render(mac, Run::ProbeFailed, Launch::Command, Some(&empty))["reason"],
        "probe_failed"
    );
    assert_eq!(
        render(mac, Run::On, Launch::Command, None)["mode"],
        "unsandboxed"
    );
    assert_eq!(
        render(mac, Run::On, Launch::UserConfig, Some(&empty))["mode"],
        "declared_only"
    );
}

#[test]
#[cfg(unix)]
fn sandbox_cross_check_uses_only_supported_observations() {
    use super::observed::outside_write_roots;
    use std::path::Path;

    let paths = [
        Path::new("/project/granted"),
        Path::new("/private/sandbox/tmp"),
    ];
    for (observed, outside) in [
        ("/project/granted/nested/file", false),
        ("/project/granted-sibling/file", true),
        ("/private/sandbox/tmp/part/file", false),
        ("relative-to-an-unknown-cwd", false),
        ("/dev/null", false),
        ("/dev/dtracehelper", false),
        ("/dev/stderr", false),
        ("/dev/stdout", false),
        ("/dev/tty", false),
    ] {
        assert_eq!(outside_write_roots(observed, &paths), outside, "{observed}");
    }
}

#[test]
fn sandbox_review_remote_mcp_limits_only_the_header_helper() {
    use super::part::{Launch, Run, state};
    use crate::{
        agents::Agent,
        checksum::{Entry, EntryKind},
        executable::{EntryFiles, executable_parts},
        output::sandbox::wording,
        powers::PowerTable,
    };

    let entries = [Entry {
        path: ".mcp.json".into(),
        kind: EntryKind::File,
        bytes: br#"{"remote":{"type":"http","url":"https://example.org/api","headersHelper":"echo headers"}}"#.to_vec(),
    }];
    let executable = executable_parts(&entries, &EntryFiles::new(&entries)).unwrap();
    let launch = Launch::for_part(&executable.parts[0], Agent::Claude);
    let expected = [
        "ks limits only the header helper command.",
        "The agent reaches the server itself. ks only shows its address: `https://example.org/api`",
    ];
    for (os, landlock_abi, sandbox_exec) in [(Os::Macos, None, true), (Os::Linux, Some(3), false)] {
        let status = state(
            Capability {
                os,
                landlock_abi,
                sandbox_exec,
            },
            Run::On,
            launch,
            Some(&PowerTable::default()),
        );
        let rendered = wording(
            &status,
            Some("https://user:secret@example.org/api?token=secret#secret"),
        );
        assert_eq!(rendered, expected);
        assert_eq!(
            serde_json::to_value(&status).unwrap()["mode"],
            "helper_only"
        );
        assert!(status.not_enforced.contains(&"net"));
        println!("{os:?}: {}", rendered.join(" "));
    }
}
