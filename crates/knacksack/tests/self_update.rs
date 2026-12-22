#![cfg(all(
    debug_assertions,
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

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
    #[cfg(windows)]
    assert!(!install.companion.with_extension("exe.old").exists());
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

#[cfg(unix)]
#[test]
fn self_update_refreshes_the_stable_launcher() {
    let install = Install::new("bin");
    let release = Release::new(&newer_version(), Assets::Verified);
    let state = install.root.join("state");
    fs::create_dir_all(state.join("bin")).unwrap();
    use std::os::unix::fs::{PermissionsExt, symlink};
    fs::set_permissions(state.join("bin"), fs::Permissions::from_mode(0o700)).unwrap();
    symlink(install.root.join("old"), state.join("bin/ks")).unwrap();
    let stable = install.root.canonicalize().unwrap().join("stable");
    fs::create_dir(&stable).unwrap();
    let canonical = install.ks.canonicalize().unwrap();
    symlink(&canonical, stable.join("ks")).unwrap();
    install
        .command(&release.base())
        .env("KNACKSACK_STATE_DIR", &state)
        .env("PATH", &stable)
        .assert()
        .success();
    assert_eq!(
        fs::read_link(state.join("bin/ks")).unwrap(),
        if cfg!(target_os = "linux") {
            canonical
        } else {
            stable.join("ks")
        }
    );
    release.finish();
}

#[cfg(unix)]
#[test]
fn self_update_without_a_recorded_launcher_leaves_state_alone() {
    for (version, assets) in [
        (CURRENT.to_owned(), Assets::None),
        (newer_version(), Assets::Verified),
    ] {
        let install = Install::new("bin");
        let release = Release::new(&version, assets);
        let state = install.root.join("state");
        install
            .command(&release.base())
            .env("KNACKSACK_STATE_DIR", &state)
            .assert()
            .success();
        assert!(!state.exists());
        release.finish();
    }
}

#[cfg(unix)]
#[test]
fn self_update_reports_launcher_errors_after_a_successful_install() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let install = Install::new("bin");
    let release = Release::new(&newer_version(), Assets::Verified);
    let state = install.root.join("state");
    fs::create_dir_all(state.join("bin")).unwrap();
    fs::set_permissions(state.join("bin"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink(install.root.join("old"), state.join("bin/ks")).unwrap();
    install
        .command(&release.base())
        .env("KNACKSACK_STATE_DIR", &state)
        .assert()
        .success()
        .stderr(contains("warning:"))
        .stderr(contains("help:"))
        .stderr(contains("0700"));
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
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
fn check_uses_proxy_variables_for_the_release_request() {
    let install = Install::new("bin");
    for variable in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        let proxy = Release::serve_with_tunnel(
            Some("release.invalid:80"),
            vec![(
                "/releases/latest".into(),
                "302 Found",
                format!("Location: /releases/tag/v{CURRENT}\r\n"),
                vec![],
            )],
        );
        install
            .command("http://release.invalid/releases")
            .env(variable, format!("http://{}", proxy.address))
            .arg("--check")
            .assert()
            .success()
            .stderr(contains("Already up to date"));
        proxy.finish();
    }
}

#[test]
fn check_bypasses_http_proxy_for_a_no_proxy_host() {
    let install = Install::new("bin");
    let release = Release::new(CURRENT, Assets::None);
    let proxy = Release::no_requests();
    install
        .command(&release.base())
        .env("HTTP_PROXY", format!("http://{}", proxy.address))
        .env("NO_PROXY", "127.0.0.1")
        .arg("--check")
        .assert()
        .success()
        .stderr(contains("Already up to date"));
    release.finish();
    proxy.finish();
}

#[test]
fn tls_failure_explains_certificate_and_proxy_configuration() {
    let install = Install::new("bin");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let base = format!("https://{address}/releases");
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut header = [0; 5];
        conn.read_exact(&mut header).unwrap();
        assert_eq!(header[0], 22); // Handshake record.
        let length = u16::from_be_bytes([header[3], header[4]]);
        conn.read_exact(&mut vec![0; usize::from(length)]).unwrap();
        // TLS record containing a fatal handshake_failure alert.
        conn.write_all(&[21, 3, 3, 0, 2, 2, 40]).unwrap();
    });
    let assertion = install
        .command(&base)
        .args(["--check", "--json"])
        .assert()
        .code(1);
    drop(TcpStream::connect(address));
    server.join().unwrap();
    let document: serde_json::Value =
        serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    let help = document["error"]["help"][0].as_str().unwrap();
    assert!(help.contains("OS certificate store"), "{help}");
    assert!(help.contains("proxy environment variables"), "{help}");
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
fn cargo_install_root_uses_the_package_manager_without_network() {
    let install = Install::new("custom-root/bin");
    let release = Release::no_requests();
    install
        .command(&release.base())
        .env("CARGO_INSTALL_ROOT", install.root.join("custom-root"))
        .assert()
        .success()
        .stderr(contains("cargo install knacksack --force"));
    install.assert_untouched();
    release.finish();
}

#[test]
fn refuses_to_update_a_renamed_executable() {
    let mut install = Install::new("bin");
    let renamed = install.ks.with_file_name(executable("ks-dev"));
    fs::rename(&install.ks, &renamed).unwrap();
    install.ks = renamed;
    let release = Release::no_requests();
    install
        .command(&release.base())
        .assert()
        .code(1)
        .stderr(contains("ks-dev"))
        .stderr(contains(if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        }));
    install.assert_untouched();
    release.finish();
}

#[test]
fn refuses_to_update_an_executable_in_a_cargo_build_tree() {
    for bin_dir in ["target/debug", "target/release/deps"] {
        let install = Install::new(bin_dir);
        let release = Release::no_requests();
        install
            .command(&release.base())
            .assert()
            .code(1)
            .stderr(contains(
                "this executable is not a knacksack install target",
            ))
            .stderr(contains(if cfg!(windows) {
                "install.ps1"
            } else {
                "install.sh"
            }));
        install.assert_clean();
        release.finish();
    }
}

#[test]
fn accepts_the_installed_name_case_insensitively() {
    let mut install = Install::new("bin");
    let temporary = install.ks.with_file_name(executable("temporary"));
    let renamed = install.ks.with_file_name(executable("KS"));
    fs::rename(&install.ks, &temporary).unwrap();
    fs::rename(temporary, &renamed).unwrap();
    install.ks = renamed;
    let release = Release::new(&newer_version(), Assets::Verified);
    install.command(&release.base()).assert().success();
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(&install.companion).unwrap(), REPLACEMENT);
    assert!(!install.stage().exists());
    release.finish();
}

#[test]
fn existing_stage_names_the_exact_removal_command() {
    let install = Install::new("bin");
    let stage = install.stage();
    fs::create_dir(&stage).unwrap();
    let release = Release::new(&newer_version(), Assets::None);
    let assertion = install
        .command(&release.base())
        .arg("--json")
        .assert()
        .code(1)
        .stderr(contains("help:"));
    let document: serde_json::Value =
        serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    let path = stage.canonicalize().unwrap();
    let command = if cfg!(windows) {
        "Remove-Item -Recurse -LiteralPath"
    } else {
        "rm -r --"
    };
    let help = document["error"]["help"][0].as_str().unwrap();
    assert!(
        help.contains("check the staging directory for backup binaries"),
        "{help}"
    );
    assert!(
        help.contains(&format!("{}.old", executable("ks"))),
        "{help}"
    );
    assert!(
        help.contains(&format!("{}.old", executable("knacksack"))),
        "{help}"
    );
    assert!(
        help.contains(&format!("`{command} '{}'`", path.display())),
        "{help}"
    );
    assert!(stage.is_dir());
    install.assert_untouched();
    release.finish();
}

#[test]
fn restores_stale_backups_before_fetching_assets() {
    let install = Install::new("bin");
    let stage = install.stage();
    fs::create_dir(&stage).unwrap();
    fs::rename(
        &install.companion,
        stage.join(format!("{}.old", executable("knacksack"))),
    )
    .unwrap();
    fs::write(&install.companion, b"partially installed replacement").unwrap();
    age_stage(&stage);
    let release = Release::new(&newer_version(), Assets::MissingSums);
    install
        .command(&release.base())
        .assert()
        .code(1)
        .stderr(contains("could not verify the knacksack download"));
    install.assert_clean();
    release.finish();
}

#[test]
fn takes_over_an_expired_recovery_claim() {
    let install = Install::new("bin");
    let stage = install.stage();
    let claim = stage.join("recovering");
    fs::create_dir_all(&claim).unwrap();
    fs::rename(
        &install.companion,
        stage.join(format!("{}.old", executable("knacksack"))),
    )
    .unwrap();
    age_stage(&claim);
    age_stage(&stage);

    let release = Release::new(&newer_version(), Assets::Verified);
    install.command(&release.base()).assert().success();
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(&install.companion).unwrap(), REPLACEMENT);
    assert!(!stage.exists());
    release.finish();
}

#[test]
fn a_fresh_recovery_claim_still_blocks_recovery_of_a_stale_stage() {
    let install = Install::new("bin");
    let stage = install.stage();
    let claim = stage.join("recovering");
    fs::create_dir_all(&claim).unwrap();
    let backup = stage.join(format!("{}.old", executable("knacksack")));
    fs::write(&backup, b"backup").unwrap();
    age_stage(&stage);

    let release = Release::new(&newer_version(), Assets::None);
    install
        .command(&release.base())
        .assert()
        .code(1)
        .stderr(contains("could not stage the knacksack update"));
    assert!(claim.is_dir());
    assert_eq!(fs::read(backup).unwrap(), b"backup");
    install.assert_untouched();
    release.finish();
}

#[test]
fn check_leaves_stale_backups_for_the_next_update() {
    let install = Install::new("bin");
    let stage = install.stage();
    fs::create_dir(&stage).unwrap();
    let backup = stage.join(format!("{}.old", executable("knacksack")));
    fs::rename(&install.companion, &backup).unwrap();
    age_stage(&stage);
    let release = Release::new(CURRENT, Assets::None);
    install
        .command(&release.base())
        .arg("--check")
        .assert()
        .success();
    assert_eq!(fs::read(backup).unwrap(), COMPANION);
    assert!(!install.companion.exists());
    release.finish();

    let release = Release::new(CURRENT, Assets::None);
    install
        .command(&release.base())
        .assert()
        .success()
        .stderr(contains("Restored the interrupted install"));
    install.assert_clean();
    release.finish();
}

#[test]
fn failed_stale_recovery_keeps_the_backup_and_reports_the_removal_command() {
    let install = Install::new("bin");
    let stage = install.stage();
    fs::create_dir(&stage).unwrap();
    let backup = stage.join(format!("{}.old", executable("knacksack")));
    fs::write(&backup, COMPANION).unwrap();
    fs::remove_file(&install.companion).unwrap();
    fs::create_dir(&install.companion).unwrap();
    age_stage(&stage);
    let release = Release::new(&newer_version(), Assets::None);
    install
        .command(&release.base())
        .assert()
        .code(1)
        .stderr(contains("could not restore"))
        .stderr(contains(if cfg!(windows) {
            "Remove-Item -Recurse"
        } else {
            "rm -r"
        }));
    assert_eq!(fs::read(backup).unwrap(), COMPANION);
    assert!(install.companion.is_dir());
    release.finish();
}

#[cfg(unix)]
#[test]
fn read_only_install_directory_reports_write_help() {
    use std::os::unix::fs::PermissionsExt;

    let install = Install::new("bin");
    let bin = install.ks.parent().unwrap();
    fs::set_permissions(bin, fs::Permissions::from_mode(0o555)).unwrap();
    let can_write = fs::create_dir(install.stage()).is_ok();
    if can_write {
        fs::remove_dir(install.stage()).unwrap();
    }
    let release = Release::new(&newer_version(), Assets::None);
    let output = if can_write {
        None
    } else {
        Some(install.command(&release.base()).output())
    };
    fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    if let Some(output) = output {
        let output = output.unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("check that you can write"));
        install.assert_clean();
        release.finish();
    }
}

fn age_stage(path: &std::path::Path) {
    #[cfg(not(windows))]
    let directory = fs::File::open(path);
    #[cfg(windows)]
    let directory = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
            .open(path)
    };
    directory
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3601))
        .unwrap();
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
    let numbered = install.ks.with_extension("exe.old.1");
    fs::write(&old, b"old binary").unwrap();
    fs::write(&numbered, b"older binary").unwrap();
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
    assert!(!numbered.exists());
    release.finish();
}

#[cfg(windows)]
#[test]
fn windows_updates_while_an_older_backup_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;

    let install = Install::new("bin");
    let old = install.ks.with_extension("exe.old");
    fs::write(&old, b"locked backup").unwrap();
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&old)
        .unwrap();
    let release = Release::new(&newer_version(), Assets::Verified);
    install.command(&release.base()).assert().success();
    drop(handle);
    assert_eq!(fs::read(old).unwrap(), b"locked backup");
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(&install.companion).unwrap(), REPLACEMENT);
    assert!(!install.companion.with_extension("exe.old").exists());
    assert!(!install.stage().exists());
    release.finish();
}

#[test]
fn unusual_nonbinary_entries_and_dot_prefixed_binaries_are_accepted() {
    let install = Install::new("bin");
    let release = Release::new(
        &newer_version(),
        Assets::Archive(ArchiveContents::DotPrefix),
    );
    install.command(&release.base()).assert().success();
    assert_eq!(fs::read(&install.ks).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(&install.companion).unwrap(), REPLACEMENT);
    assert!(!install.stage().exists());
    release.finish();
}

#[test]
fn invalid_archives_leave_the_installed_pair_and_directory_untouched() {
    for contents in [
        ArchiveContents::ParentPath,
        ArchiveContents::AbsolutePath,
        ArchiveContents::Symlink,
        ArchiveContents::Duplicate,
        ArchiveContents::MissingCompanion,
        ArchiveContents::EmptyBinary,
        #[cfg(unix)]
        ArchiveContents::TruncatedGzip,
    ] {
        let install = Install::new("bin");
        let release = Release::new(&newer_version(), Assets::Archive(contents));
        install
            .command(&release.base())
            .assert()
            .code(1)
            .stderr(contains("could not extract the knacksack binaries"));
        install.assert_clean();
        release.finish();
    }
}

#[test]
fn missing_release_assets_leave_the_install_untouched() {
    for (assets, cause) in [
        (Assets::MissingSums, "404"),
        (Assets::MissingArchive, "404"),
        (Assets::ArchiveUnlisted, "SHA256SUMS has no entry"),
    ] {
        let install = Install::new("bin");
        let release = Release::new(&newer_version(), assets);
        install
            .command(&release.base())
            .assert()
            .code(1)
            .stderr(contains("could not verify the knacksack download"))
            .stderr(contains(cause));
        install.assert_clean();
        release.finish();
    }
}

#[test]
fn unusable_latest_responses_leave_the_install_untouched() {
    for (status, headers, cause) in [
        ("200 OK", "", "expected a release redirect"),
        (
            "302 Found",
            "",
            "the release redirect has no Location header",
        ),
        (
            "302 Found",
            "Location: /releases/latest\r\n",
            "does not point to a version tag",
        ),
    ] {
        let install = Install::new("bin");
        let release = Release::serve(vec![(
            "/releases/latest".into(),
            status,
            headers.into(),
            vec![],
        )]);
        install
            .command(&release.base())
            .assert()
            .code(1)
            .stderr(contains(cause));
        install.assert_clean();
        release.finish();
    }
}

#[test]
fn an_older_release_does_not_downgrade_the_install() {
    let install = Install::new("bin");
    let release = Release::new("0.0.0-0", Assets::None);
    install
        .command(&release.base())
        .assert()
        .success()
        .stderr(contains("Already up to date"));
    install.assert_clean();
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
        knacksack::exec_support::wait_until_executable(&ks);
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

    fn stage(&self) -> PathBuf {
        self.ks.with_file_name(".knacksack-update")
    }

    fn assert_clean(&self) {
        self.assert_untouched();
        assert_eq!(fs::read_dir(self.ks.parent().unwrap()).unwrap().count(), 2);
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
    MissingSums,
    MissingArchive,
    ArchiveUnlisted,
    Archive(ArchiveContents),
}

#[derive(Clone, Copy)]
enum ArchiveContents {
    Standard,
    DotPrefix,
    ParentPath,
    AbsolutePath,
    Symlink,
    Duplicate,
    MissingCompanion,
    EmptyBinary,
    #[cfg(unix)]
    TruncatedGzip,
}

impl ArchiveContents {
    fn entries(self, folder: &str) -> Vec<(String, &'static [u8], bool)> {
        let ks = executable("ks");
        let companion = executable("knacksack");
        let mut entries = vec![
            (format!("{folder}/{ks}"), REPLACEMENT, false),
            (format!("{folder}/{companion}"), REPLACEMENT, false),
        ];
        match self {
            Self::Standard => entries.push((format!("{folder}/README.md"), b"ignored", false)),
            Self::DotPrefix => {
                for (name, _, _) in &mut entries {
                    name.insert_str(0, "./");
                }
                entries.push((format!("{folder}/docs/a:b"), b"ignored", false));
            }
            Self::ParentPath => entries.push((format!("../{ks}"), REPLACEMENT, false)),
            Self::AbsolutePath => entries.push((format!("/{folder}/{ks}"), REPLACEMENT, false)),
            Self::Symlink => entries[0].2 = true,
            Self::Duplicate => {
                let (name, bytes, linked) = entries[0].clone();
                let name = if cfg!(windows) {
                    format!("{folder}/{}", executable("xs"))
                } else {
                    name
                };
                entries.push((name, bytes, linked));
            }
            Self::MissingCompanion => {
                entries.pop();
            }
            Self::EmptyBinary => entries[0].1 = b"",
            #[cfg(unix)]
            Self::TruncatedGzip => {}
        }
        entries
    }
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
            let archive = archive(
                &folder,
                match assets {
                    Assets::Archive(contents) => contents,
                    _ => ArchiveContents::Standard,
                },
            );
            let checksum = if matches!(assets, Assets::BadChecksum) {
                "0".repeat(64)
            } else {
                format!("{:x}", Sha256::digest(&archive))
            };
            let prefix = format!("/releases/download/v{version}");
            responses.push((
                format!("{prefix}/SHA256SUMS"),
                if matches!(assets, Assets::MissingSums) {
                    "404 Not Found"
                } else {
                    "200 OK"
                },
                String::new(),
                if matches!(assets, Assets::ArchiveUnlisted) {
                    format!("{checksum}  another-archive\n").into_bytes()
                } else {
                    format!("{checksum}  {filename}\n").into_bytes()
                },
            ));
            if !matches!(assets, Assets::MissingSums | Assets::ArchiveUnlisted) {
                responses.push((
                    format!("{prefix}/{filename}"),
                    if matches!(assets, Assets::MissingArchive) {
                        "404 Not Found"
                    } else {
                        "200 OK"
                    },
                    String::new(),
                    archive,
                ));
            }
        }
        Self::serve(responses)
    }

    fn no_requests() -> Self {
        Self::serve(Vec::new())
    }

    fn serve(responses: Vec<(String, &'static str, String, Vec<u8>)>) -> Self {
        Self::serve_with_tunnel(None, responses)
    }

    fn serve_with_tunnel(
        authority: Option<&'static str>,
        responses: Vec<(String, &'static str, String, Vec<u8>)>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let expected = responses.len();
        let server = thread::spawn(move || {
            let mut requests = 0;
            for incoming in listener.incoming() {
                let conn = incoming.unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(conn);
                let Some(mut request) = read_request(&mut reader) else {
                    break;
                };
                if let Some(authority) = authority {
                    assert_eq!(request, format!("CONNECT {authority} HTTP/1.1\r\n"));
                    reader
                        .get_mut()
                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .unwrap();
                    request = read_request(&mut reader).unwrap();
                }
                let conn = reader.get_mut();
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

fn read_request(reader: &mut BufReader<TcpStream>) -> Option<String> {
    let mut request = String::new();
    if reader.read_line(&mut request).unwrap() == 0 {
        return None;
    }
    let mut header = String::new();
    while reader.read_line(&mut header).unwrap() != 0 && header != "\r\n" {
        header.clear();
    }
    Some(request)
}

#[cfg(unix)]
fn archive(folder: &str, contents: ArchiveContents) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, bytes, linked) in contents.entries(folder) {
        let mut header = tar::Header::new_gnu();
        let bytes = if linked { &[] } else { bytes };
        if linked {
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_link_name("other").unwrap();
        }
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        // Preserve the fixture name verbatim, including the leading dot or slash.
        assert!(name.len() < 100);
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        archive.append(&header, bytes).unwrap();
    }
    let mut bytes = archive.into_inner().unwrap().finish().unwrap();
    if matches!(contents, ArchiveContents::TruncatedGzip) {
        bytes.truncate(bytes.len() - 4);
    }
    bytes
}

#[cfg(windows)]
fn archive(folder: &str, contents: ArchiveContents) -> Vec<u8> {
    use std::io::Cursor;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes, linked) in contents.entries(folder) {
        if linked {
            archive.add_symlink(name, "other", options).unwrap();
        } else {
            archive.start_file(name, options).unwrap();
            archive.write_all(bytes).unwrap();
        }
    }
    let mut bytes = archive.finish().unwrap().into_inner();
    if matches!(contents, ArchiveContents::Duplicate) {
        // The writer requires unique names. Give the last entry the same name
        // as the first in both the local header and the central directory.
        let placeholder = format!("{folder}/xs.exe");
        let replacement = format!("{folder}/ks.exe");
        let offsets: Vec<_> = bytes
            .windows(placeholder.len())
            .enumerate()
            .filter_map(|(offset, window)| (window == placeholder.as_bytes()).then_some(offset))
            .collect();
        assert_eq!(offsets.len(), 2);
        for offset in offsets {
            bytes[offset..offset + replacement.len()].copy_from_slice(replacement.as_bytes());
        }
    }
    bytes
}
