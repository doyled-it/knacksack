#![cfg(all(
    debug_assertions,
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use assert_cmd::Command;
use predicates::str::{contains, is_empty};
use sha2::{Digest, Sha256};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPLACEMENT: &[u8] = b"verified replacement binary";
const COMPANION: &[u8] = b"original companion binary";

#[test]
fn updates_both_binaries_from_the_verified_archive() {
    let install = Install::new("bin");
    let latest = newer_version();
    let release = Release::new(&latest, Assets::Verified);
    install
        .command(&release.base())
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(contains(format!("Updated knacksack {CURRENT} to {latest}")));
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(&install.companion).unwrap(), REPLACEMENT);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&install.ks).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    release.finish();
}

#[test]
fn matching_release_is_already_up_to_date() {
    let install = Install::new("bin");
    let release = Release::new(CURRENT, Assets::None);
    install
        .command(&release.base())
        .assert()
        .success()
        .stderr(contains("Already up to date"));
    install.assert_untouched();
    release.finish();
}

#[test]
fn checksum_mismatch_preserves_both_binaries_and_reports_a_json_error() {
    let install = Install::new("bin");
    let release = Release::new(&newer_version(), Assets::BadChecksum);
    let assertion = install
        .command(&release.base())
        .args(["--json", "--quiet"])
        .assert()
        .code(1)
        .stderr(contains("checksum mismatch"))
        .stderr(contains("help:"));
    let json: serde_json::Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    assert_eq!(json["status"], "error");
    assert_eq!(json["error"]["code"], 1);
    install.assert_untouched();
    assert_eq!(
        fs::read_dir(install.ks.parent().unwrap()).unwrap().count(),
        2
    );
    release.finish();
}

#[test]
fn cargo_install_uses_the_package_manager_without_network() {
    let install = Install::new("custom-cargo/bin");
    let release = Release::no_requests();
    install
        .command(&release.base())
        .env("CARGO_HOME", install.root.join("custom-cargo"))
        .assert()
        .success()
        .stderr(contains("cargo install knacksack --force"));
    install.assert_untouched();
    release.finish();
}

#[test]
fn homebrew_install_uses_the_package_manager_without_network() {
    let install = Install::new("opt/homebrew/Cellar/knacksack/0.1.0/bin");
    let release = Release::no_requests();
    install
        .command(&release.base())
        .assert()
        .success()
        .stderr(contains("brew upgrade knacksack"));
    install.assert_untouched();
    release.finish();
}

#[cfg(windows)]
#[test]
fn windows_cleans_old_binaries_only_during_self_update() {
    let install = Install::new("bin");
    let old = install.ks.with_extension("exe.old");
    fs::write(&old, b"old binary").unwrap();
    let release = Release::new(CURRENT, Assets::None);
    install
        .command(&release.base())
        .arg("--check")
        .assert()
        .success();
    assert!(old.exists());
    release.finish();

    let release = Release::no_requests();
    install
        .command(&release.base())
        .arg("--version")
        .assert()
        .success();
    assert!(old.exists());
    release.finish();

    let release = Release::new(CURRENT, Assets::None);
    install.command(&release.base()).assert().success();
    assert!(!old.exists());
    release.finish();
}

#[test]
fn check_reports_the_latest_release_without_downloading_it() {
    let install = Install::new("bin");
    let latest = newer_version();
    let release = Release::new(&latest, Assets::None);
    install
        .command(&release.base())
        .arg("--check")
        .assert()
        .success()
        .stderr(contains(format!(
            "Update available for knacksack {CURRENT} to {latest}"
        )));
    install.assert_untouched();
    release.finish();
}

#[test]
fn json_check_writes_a_single_document_without_status_lines() {
    let install = Install::new("bin");
    let latest = newer_version();
    let release = Release::new(&latest, Assets::None);
    let assertion = install
        .command(&release.base())
        .args(["--check", "--json"])
        .assert()
        .success()
        .stderr(is_empty());
    let json: serde_json::Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    assert_eq!(json["status"], "ok");
    assert_eq!(json["action"], "update_available");
    assert_eq!(json["current_version"], CURRENT);
    assert_eq!(json["latest_version"], latest);
    release.finish();
}

#[test]
fn quiet_suppresses_success_status() {
    let install = Install::new("bin");
    let release = Release::new(CURRENT, Assets::None);
    install
        .command(&release.base())
        .arg("--quiet")
        .assert()
        .success()
        .stdout(is_empty())
        .stderr(is_empty());
    release.finish();
}

fn newer_version() -> String {
    let current = semver::Version::parse(CURRENT).unwrap();
    format!("{}.0.0", current.major + 1)
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

struct Install {
    root: PathBuf,
    ks: PathBuf,
    companion: PathBuf,
}

impl Install {
    fn new(bin_dir: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ks-self-update-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bin = root.join(bin_dir);
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir(root.join("home")).unwrap();
        let ks = bin.join(executable("ks"));
        let companion = bin.join(executable("knacksack"));
        fs::copy(env!("CARGO_BIN_EXE_ks"), &ks).unwrap();
        fs::write(&companion, COMPANION).unwrap();
        Self {
            root,
            ks,
            companion,
        }
    }

    fn command(&self, base: &str) -> Command {
        let mut command = Command::new(&self.ks);
        let home = self.root.join("home");
        command
            .env_clear()
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("KS_RELEASE_BASE_URL", base)
            .args(["self", "update"])
            .timeout(Duration::from_secs(10));
        #[cfg(windows)]
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    }

    fn assert_untouched(&self) {
        assert_eq!(
            fs::read(&self.ks).unwrap(),
            fs::read(env!("CARGO_BIN_EXE_ks")).unwrap()
        );
        assert_eq!(fs::read(&self.companion).unwrap(), COMPANION);
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

enum Assets {
    None,
    Verified,
    BadChecksum,
}

struct Release {
    address: SocketAddr,
    server: Option<JoinHandle<usize>>,
    expected: usize,
}

impl Release {
    fn new(version: &str, assets: Assets) -> Self {
        let redirect = format!("Location: /releases/tag/v{version}\r\n");
        let mut responses = vec![("/releases/latest".into(), "302 Found", redirect, Vec::new())];
        if !matches!(assets, Assets::None) {
            let target = match std::env::consts::OS {
                "macos" => "apple-darwin",
                "linux" => "unknown-linux-musl",
                "windows" => "pc-windows-msvc",
                _ => unreachable!(),
            };
            let folder = format!("knacksack-{version}-{}-{target}", std::env::consts::ARCH);
            let filename = format!("{folder}.{}", if cfg!(windows) { "zip" } else { "tar.gz" });
            let archive = archive(&folder);
            let checksum = if matches!(assets, Assets::BadChecksum) {
                "0".repeat(64)
            } else {
                format!("{:x}", Sha256::digest(&archive))
            };
            let prefix = format!("/releases/download/v{version}");
            responses.push((
                format!("{prefix}/SHA256SUMS"),
                "200 OK",
                String::new(),
                format!("{checksum}  {filename}\n").into_bytes(),
            ));
            responses.push((
                format!("{prefix}/{filename}"),
                "200 OK",
                String::new(),
                archive,
            ));
        }
        Self::serve(responses)
    }

    fn no_requests() -> Self {
        Self::serve(Vec::new())
    }

    fn serve(responses: Vec<(String, &'static str, String, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let expected = responses.len();
        let server = thread::spawn(move || {
            let mut requests = 0;
            for incoming in listener.incoming() {
                let mut conn = incoming.unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(&mut conn);
                if reader.read_line(&mut request).unwrap() == 0 {
                    break;
                }
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = request.split_ascii_whitespace().nth(1).unwrap();
                let response = responses.get(requests).filter(|entry| entry.0 == path);
                let (status, headers, body) = response
                    .map(|entry| (entry.1, entry.2.as_str(), entry.3.as_slice()))
                    .unwrap_or(("404 Not Found", "", &[]));
                write!(
                    conn,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                conn.write_all(body).unwrap();
                requests += 1;
            }
            requests
        });
        Self {
            address,
            server: Some(server),
            expected,
        }
    }

    fn base(&self) -> String {
        format!("http://{}/releases", self.address)
    }

    fn stop(&mut self) -> thread::Result<usize> {
        drop(TcpStream::connect(self.address));
        self.server.take().unwrap().join()
    }

    fn finish(mut self) {
        assert_eq!(self.stop().unwrap(), self.expected);
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        if self.server.is_some() {
            let _ = self.stop();
        }
    }
}

#[cfg(unix)]
fn archive(folder: &str) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, bytes) in [
        ("ks", REPLACEMENT),
        ("knacksack", REPLACEMENT),
        ("README.md", b"ignored"),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        let path = std::path::Path::new(folder).join(name);
        archive.append_data(&mut header, path, bytes).unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap()
}

#[cfg(windows)]
fn archive(folder: &str) -> Vec<u8> {
    use std::io::Cursor;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for name in ["ks", "knacksack"] {
        archive
            .start_file(format!("{folder}/{}", executable(name)), options)
            .unwrap();
        archive.write_all(REPLACEMENT).unwrap();
    }
    archive.finish().unwrap().into_inner()
}
