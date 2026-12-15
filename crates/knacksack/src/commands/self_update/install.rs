use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(windows)]
const BINARIES: [&str; 2] = ["ks.exe", "knacksack.exe"];
#[cfg(not(windows))]
const BINARIES: [&str; 2] = ["ks", "knacksack"];

const STAGE_DIR: &str = ".knacksack-update";
const STALE_AFTER: Duration = Duration::from_secs(3600);

pub(super) fn installed_name(exe: &Path) -> Option<&'static str> {
    let name = exe.file_name()?.to_str()?;
    BINARIES
        .into_iter()
        .find(|binary| name.eq_ignore_ascii_case(binary))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum InstallKind {
    Cargo,
    Homebrew,
    Standalone,
}

pub(super) fn kind_from_environment(exe: &Path) -> InstallKind {
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = path_from_env(home_var);
    let cargo_home = path_from_env("CARGO_HOME");
    let default_cargo = home.as_ref().map(|path| path.join(".cargo"));
    let cargo_install_root = path_from_env("CARGO_INSTALL_ROOT");
    let cargo_bins: Vec<_> = [cargo_install_root, cargo_home, default_cargo]
        .into_iter()
        .flatten()
        .filter_map(|path| path.join("bin").canonicalize().ok())
        .collect();
    let linuxbrew = home.map(|path| {
        path.join(".linuxbrew")
            .canonicalize()
            .unwrap_or(path.join(".linuxbrew"))
    });
    classify(exe, &cargo_bins, linuxbrew.as_deref())
}

fn path_from_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn classify(exe: &Path, cargo_bins: &[PathBuf], linuxbrew: Option<&Path>) -> InstallKind {
    if cargo_bins.iter().any(|bin| exe.parent() == Some(bin)) {
        return InstallKind::Cargo;
    }
    // The canonical path of a Homebrew executable resolves through the keg.
    let cellar = exe.ancestors().any(|path| {
        path.file_name().is_some_and(|name| name == "knacksack")
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "Cellar")
    });
    let linuxbrew = [
        linuxbrew,
        Some(Path::new("/home/linuxbrew/.linuxbrew")),
        Some(Path::new("/linuxbrew/.linuxbrew")),
    ]
    .into_iter()
    .flatten()
    .any(|prefix| exe.starts_with(prefix));
    if cellar || linuxbrew {
        InstallKind::Homebrew
    } else {
        InstallKind::Standalone
    }
}

pub(super) struct Stage {
    dir: PathBuf,
    path: PathBuf,
    exe: PathBuf,
    preserve: bool,
    pub(super) restored: bool,
}

#[derive(Debug)]
pub(super) enum StageError {
    Io(io::Error),
    Occupied(PathBuf, io::Error),
}

impl Stage {
    pub(super) fn new(exe: &Path) -> Result<Self, StageError> {
        let dir = exe.parent().expect("validated installed executable");
        let mut stage = Self {
            dir: dir.to_path_buf(),
            path: dir.join(STAGE_DIR),
            exe: exe.to_path_buf(),
            preserve: true,
            restored: false,
        };
        let builder = DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        // Creating the directory exclusively also serializes concurrent updates.
        match builder.create(&stage.path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                stage
                    .recover()
                    .map_err(|err| StageError::Occupied(stage.path.clone(), err))?;
            }
            Err(err) => return Err(StageError::Io(err)),
        }
        stage.preserve = false;
        Ok(stage)
    }

    pub(super) fn exists(dir: &Path) -> bool {
        dir.join(STAGE_DIR).symlink_metadata().is_ok()
    }

    fn recover(&mut self) -> io::Result<()> {
        let metadata = self.path.symlink_metadata()?;
        if !is_stale_directory(&metadata)? {
            return Err(io::Error::other("an update is active or was interrupted"));
        }
        // Claim this directory before touching any backups. Keep the directory in place
        // so other update processes still see it as occupied.
        let claim = self.path.join("recovering");
        let owned_claim = claim_recovery(&claim)
            .map_err(|err| io::Error::other(format!("could not claim recovery: {err}")))?;
        let result = self.recover_claimed(&metadata, &claim);
        if result.is_err() {
            let _ = fs::remove_dir(&owned_claim);
        }
        // Keep the claim until the stage drops so an updater that already
        // observed the stale directory cannot take over this update.
        result
    }

    fn recover_claimed(&mut self, metadata: &Metadata, claim: &Path) -> io::Result<()> {
        if !same_directory(metadata, &self.path.symlink_metadata()?) {
            return Err(io::Error::other(
                "the staging directory changed during recovery",
            ));
        }
        let backups = BINARIES.map(|name| self.path.join(format!("{name}.old")));
        let entries = fs::read_dir(&self.path)?.collect::<Result<Vec<_>, _>>()?;
        for entry in &entries {
            if Path::new(&entry.file_name()).extension() == Some(OsStr::new("old"))
                && !backups.contains(&entry.path())
            {
                return Err(io::Error::other(format!(
                    "could not restore unrecognized backup {}",
                    entry.path().display()
                )));
            }
        }
        for (name, backup) in BINARIES.into_iter().zip(&backups) {
            let info = match backup.symlink_metadata() {
                Ok(info) => info,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            };
            let destination = self.installed_path(name);
            let restore = || {
                if info.is_symlink() {
                    let target = self.dir.join(fs::read_link(backup)?).canonicalize()?;
                    if !target.starts_with(&self.dir) || !target.is_file() {
                        return Err(io::Error::other(
                            "the backup does not link to an installed file",
                        ));
                    }
                } else if !info.is_file() {
                    return Err(io::Error::other("the backup is not a file"));
                }
                fs::rename(backup, &destination)
            };
            restore().map_err(|err| {
                io::Error::other(format!(
                    "could not restore {}: {err}",
                    destination.display()
                ))
            })?;
            self.restored = true;
        }
        for entry in entries {
            let path = entry.path();
            if path == claim || backups.contains(&path) {
                continue;
            }
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    fn installed_path(&self, name: &str) -> PathBuf {
        if installed_name(&self.exe) == Some(name) {
            self.exe.clone()
        } else {
            self.dir.join(name)
        }
    }

    pub(super) fn archive_path(&self) -> PathBuf {
        self.path.join("archive")
    }

    pub(super) fn destinations(&self) -> io::Result<[Destination; 2]> {
        Ok([
            self.destination(BINARIES[0])?,
            self.destination(BINARIES[1])?,
        ])
    }

    fn destination(&self, name: &str) -> io::Result<Destination> {
        let path = self.installed_path(name);
        let original = match path.symlink_metadata() {
            Ok(metadata) => Some(metadata),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        if let Some(metadata) = &original {
            if metadata.is_symlink() {
                let target = path.canonicalize()?;
                if !target.starts_with(&self.dir) {
                    return Err(io::Error::other(format!(
                        "{} links outside the install directory to {}",
                        path.display(),
                        target.display()
                    )));
                }
                if !target.is_file() {
                    return Err(io::Error::other(format!(
                        "{} does not link to a file",
                        path.display()
                    )));
                }
            } else if !metadata.is_file() {
                return Err(io::Error::other(format!(
                    "{} is not a file",
                    path.display()
                )));
            }
        }
        #[cfg(windows)]
        let backup = self.dir.join(format!("{name}.old"));
        #[cfg(not(windows))]
        let backup = self.path.join(format!("{name}.old"));
        Ok(Destination {
            path,
            staged: self.path.join(name),
            backup,
            original,
        })
    }

    pub(super) fn swap(&mut self, destinations: &mut [Destination; 2]) -> io::Result<()> {
        #[cfg(windows)]
        for dest in destinations
            .iter_mut()
            .filter(|dest| dest.original.is_some())
        {
            dest.backup = available_backup(&dest.backup)?;
        }
        #[cfg(not(windows))]
        for dest in destinations.iter() {
            dest.backup_original()?;
        }
        let mut applied = Vec::new();
        for dest in destinations.iter() {
            #[cfg(windows)]
            if dest.original.is_some()
                && let Err(err) = rename_retrying(&dest.path, &dest.backup)
            {
                return Err(self.rollback(applied, dest, err));
            }
            if let Err(err) = rename_retrying(&dest.staged, &dest.path) {
                #[cfg(windows)]
                if dest.original.is_some() {
                    applied.push(dest);
                }
                return Err(self.rollback(applied, dest, err));
            }
            applied.push(dest);
        }
        #[cfg(windows)]
        for dest in applied.into_iter().filter(|dest| dest.original.is_some()) {
            let _ = fs::remove_file(&dest.backup);
        }
        Ok(())
    }

    fn rollback(
        &mut self,
        applied: Vec<&Destination>,
        failed: &Destination,
        error: io::Error,
    ) -> io::Error {
        let mut message = format!("{}: {error}", failed.path.display());
        for dest in applied.into_iter().rev() {
            let result = if dest.original.is_some() {
                rename_retrying(&dest.backup, &dest.path)
            } else {
                retry_transient(
                    || fs::remove_file(&dest.path),
                    &LOCK_RETRY_DELAYS,
                    is_transient_lock,
                )
            };
            if let Err(err) = result {
                self.preserve = true;
                message.push_str(&format!(
                    ". Could not restore {} from {}: {err}",
                    dest.path.display(),
                    dest.backup.display()
                ));
            }
        }
        io::Error::new(error.kind(), message)
    }
}

/// Waits between attempts to rename a binary that another program holds for a moment.
/// On Windows an antivirus scan or a file indexer opens a freshly written executable
/// without sharing, so a rename fails with a sharing violation until it lets go.
const LOCK_RETRY_DELAYS: [Duration; 6] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1000),
];

/// Access denied, sharing violation and lock violation.
fn is_transient_lock_code(code: i32) -> bool {
    matches!(code, 5 | 32 | 33)
}

fn is_transient_lock(error: &io::Error) -> bool {
    cfg!(windows) && error.raw_os_error().is_some_and(is_transient_lock_code)
}

fn retry_transient<T>(
    mut operation: impl FnMut() -> io::Result<T>,
    delays: &[Duration],
    transient: impl Fn(&io::Error) -> bool,
) -> io::Result<T> {
    let mut attempts = 1;
    loop {
        match operation() {
            Err(error) if transient(&error) => {
                let Some(delay) = delays.get(attempts - 1) else {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("{error}; still in use or not writable after {attempts} attempts"),
                    ));
                };
                std::thread::sleep(*delay);
                attempts += 1;
            }
            other => return other,
        }
    }
}

fn rename_retrying(from: &Path, to: &Path) -> io::Result<()> {
    retry_transient(
        || fs::rename(from, to),
        &LOCK_RETRY_DELAYS,
        is_transient_lock,
    )
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("renaming {} to {}: {error}", from.display(), to.display()),
        )
    })
}

fn is_stale_directory(metadata: &Metadata) -> io::Result<bool> {
    Ok(metadata.is_dir() && metadata.modified()?.elapsed().unwrap_or_default() > STALE_AFTER)
}

fn claim_recovery(claim: &Path) -> io::Result<PathBuf> {
    // Keep expired claims in place so contenders always try the same successor.
    // Replacing a claim could remove a fresh claim installed by another process.
    let candidates =
        std::iter::once(claim.to_path_buf()).chain((0u64..).map(|n| claim.join(n.to_string())));
    for candidate in candidates {
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err)
                if err.kind() == io::ErrorKind::AlreadyExists
                    && is_stale_directory(&candidate.symlink_metadata()?)? => {}
            Err(err) => return Err(err),
        }
    }
    unreachable!("the staging directory cannot hold that many claims")
}

#[cfg(unix)]
fn same_directory(before: &Metadata, after: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    after.is_dir() && before.dev() == after.dev() && before.ino() == after.ino()
}

#[cfg(not(unix))]
fn same_directory(before: &Metadata, after: &Metadata) -> bool {
    after.is_dir()
        && before
            .created()
            .is_ok_and(|time| after.created().ok() == Some(time))
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.preserve {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) struct Destination {
    path: PathBuf,
    staged: PathBuf,
    backup: PathBuf,
    original: Option<Metadata>,
}

impl Destination {
    #[cfg(not(windows))]
    fn backup_original(&self) -> io::Result<()> {
        if self.original.is_some() {
            #[cfg(unix)]
            if self.original.as_ref().is_some_and(Metadata::is_symlink) {
                return std::os::unix::fs::symlink(fs::read_link(&self.path)?, &self.backup);
            }
            if fs::hard_link(&self.path, &self.backup).is_err() {
                fs::copy(&self.path, &self.backup)?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn old_backups(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let prefixes = BINARIES.map(|name| format!("{name}.old"));
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(move |entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?.to_ascii_lowercase();
            prefixes
                .iter()
                .any(|prefix| {
                    name.strip_prefix(prefix).is_some_and(|suffix| {
                        suffix.is_empty()
                            || suffix.strip_prefix('.').is_some_and(|number| {
                                !number.is_empty()
                                    && number.bytes().all(|byte| byte.is_ascii_digit())
                            })
                    })
                })
                .then(|| entry.path())
        })
}

#[cfg(windows)]
pub(super) fn clean_old_if_idle(exe: &Path) {
    let dir = exe.parent().expect("validated installed executable");
    if old_backups(dir).next().is_some() {
        let Ok(_stage) = Stage::new(exe) else { return };
        for backup in old_backups(dir) {
            let _ = fs::remove_file(backup);
        }
    }
}

#[cfg(windows)]
fn available_backup(path: &Path) -> io::Result<PathBuf> {
    match fs::remove_file(path) {
        Ok(()) => return Ok(path.to_path_buf()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(path.to_path_buf()),
        Err(_) => {}
    }
    for number in 1u64.. {
        let mut candidate = path.as_os_str().to_os_string();
        candidate.push(format!(".{number}"));
        let candidate = PathBuf::from(candidate);
        match candidate.symlink_metadata() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(err) => return Err(err),
            Ok(_) => {}
        }
    }
    unreachable!("the filesystem cannot hold that many backups")
}

#[cfg(unix)]
pub(super) fn extract(path: &Path, folder: &str, stage: &Stage) -> io::Result<()> {
    let decoder = flate2::read::GzDecoder::new(File::open(path)?);
    let mut archive = tar::Archive::new(decoder);
    let mut files = ArchiveBinaries::new(stage, folder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path_bytes().into_owned();
        files.read_entry(&name, entry.header().entry_type().is_file(), &mut entry)?;
    }
    // Read to the gzip trailer so corrupt or truncated streams fail the update.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    files.finish()
}

#[cfg(windows)]
pub(super) fn extract(path: &Path, folder: &str, stage: &Stage) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    check_zip_binary_names(path, archive.central_directory_start(), folder)?;
    let mut files = ArchiveBinaries::new(stage, folder);
    for index in 0..archive.len() {
        let (name, regular) = {
            let entry = archive.by_index_raw(index)?;
            if binary_entry(entry.name_raw(), folder)?.is_none() {
                continue;
            }
            (entry.name_raw().to_vec(), entry.is_file())
        };
        let mut entry = archive.by_index(index)?;
        files.read_entry(&name, regular, &mut entry)?;
    }
    files.finish()
}

#[cfg(windows)]
fn check_zip_binary_names(path: &Path, central_start: u64, folder: &str) -> io::Result<()> {
    use std::io::{BufReader, Seek, SeekFrom};

    // ZipArchive indexes entries by name. Check the central directory before
    // that index can hide a repeated binary name.
    let mut reader = BufReader::new(File::open(path)?);
    reader.seek(SeekFrom::Start(central_start))?;
    let mut seen = [false; 2];
    loop {
        let mut signature = [0; 4];
        reader.read_exact(&mut signature)?;
        if &signature != b"PK\x01\x02" {
            return Ok(());
        }
        let mut header = [0; 42];
        reader.read_exact(&mut header)?;
        let name_len = usize::from(u16::from_le_bytes([header[24], header[25]]));
        let extra_len = i64::from(u16::from_le_bytes([header[26], header[27]]));
        let comment_len = i64::from(u16::from_le_bytes([header[28], header[29]]));
        let mut name = vec![0; name_len];
        reader.read_exact(&mut name)?;
        if let Some(index) = binary_entry(&name, folder)?
            && std::mem::replace(&mut seen[index], true)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("duplicate ZIP entry for {}", BINARIES[index]),
            ));
        }
        reader.seek_relative(extra_len + comment_len)?;
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn extract(_path: &Path, _folder: &str, _stage: &Stage) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "unsupported archive format",
    ))
}

struct ArchiveBinaries<'a> {
    stage: &'a Stage,
    folder: &'a str,
    found: [bool; 2],
}

impl<'a> ArchiveBinaries<'a> {
    fn new(stage: &'a Stage, folder: &'a str) -> Self {
        Self {
            stage,
            folder,
            found: [false; 2],
        }
    }

    fn read_entry(&mut self, name: &[u8], regular: bool, reader: &mut impl Read) -> io::Result<()> {
        let Some(index) = binary_entry(name, self.folder)? else {
            return Ok(());
        };
        let binary = BINARIES[index];
        if !regular || self.found[index] {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected exactly one regular file for {binary}"),
            ));
        }
        let mut file = File::create_new(self.stage.path.join(binary))?;
        const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
        let len = io::copy(&mut reader.take(MAX_BINARY_BYTES + 1), &mut file)?;
        if len == 0 || len > MAX_BINARY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid size for {binary}"),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        file.sync_all()?;
        self.found[index] = true;
        Ok(())
    }

    fn finish(self) -> io::Result<()> {
        if let Some(index) = self.found.iter().position(|&found| !found) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("archive is missing {}", BINARIES[index]),
            ));
        }
        Ok(())
    }
}

fn binary_entry(raw_name: &[u8], folder: &str) -> io::Result<Option<usize>> {
    let name = String::from_utf8_lossy(raw_name);
    let name = name.strip_prefix("./").unwrap_or(&name);
    if let Some(file) = name
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        && let Some(index) = BINARIES.iter().position(|&binary| file == binary)
    {
        return Ok(Some(index));
    }
    let leaf = name
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let leaf = leaf.split([':', '\0']).next().unwrap_or("");
    if BINARIES.contains(&leaf)
        && (name.contains(['\\', ':', '\0'])
            || name.split('/').any(|part| matches!(part, "" | "." | "..")))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsafe archive path {name:?}"),
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn recognizes_cargo_brew_and_standalone_paths() {
        let cargo_bins = [
            PathBuf::from("/home/me/.cargo/bin"),
            PathBuf::from("/custom/cargo/bin"),
        ];
        for (path, expected) in [
            ("/home/me/.cargo/bin/ks", InstallKind::Cargo),
            ("/custom/cargo/bin/knacksack", InstallKind::Cargo),
            (
                "/opt/homebrew/Cellar/knacksack/0.2.0/bin/ks",
                InstallKind::Homebrew,
            ),
            ("/home/linuxbrew/.linuxbrew/bin/ks", InstallKind::Homebrew),
            ("/home/me/.linuxbrew/bin/ks", InstallKind::Homebrew),
            ("/usr/local/bin/knacksack", InstallKind::Standalone),
            ("/home/me/.cargo/bin-alt/ks", InstallKind::Standalone),
        ] {
            assert_eq!(
                classify(
                    Path::new(path),
                    &cargo_bins,
                    Some(Path::new("/home/me/.linuxbrew"))
                ),
                expected
            );
        }
    }

    #[test]
    fn selects_only_expected_entries_and_rejects_unsafe_paths() {
        let folder = "release";
        for (index, name) in BINARIES.iter().enumerate() {
            assert_eq!(
                binary_entry(format!("{folder}/{name}").as_bytes(), folder).unwrap(),
                Some(index)
            );
            assert_eq!(
                binary_entry(format!("other/{name}").as_bytes(), folder).unwrap(),
                None
            );
            for invalid in [
                format!("/release/{name}"),
                format!("release/../{name}"),
                format!(r"release\{name}"),
                format!("C:/release/{name}"),
                format!("release/{name}/"),
            ] {
                assert!(
                    binary_entry(invalid.as_bytes(), folder).is_err(),
                    "{invalid}"
                );
            }
        }
        assert_eq!(binary_entry(b"release/README.md", folder).unwrap(), None);
        assert_eq!(binary_entry(b"release/", folder).unwrap(), None);
        assert_eq!(binary_entry(b"../outside", folder).unwrap(), None);
        assert_eq!(binary_entry(b"release/\xff", folder).unwrap(), None);
    }

    #[test]
    fn requires_two_distinct_nonempty_regular_files() {
        let install = Scratch::new();
        let stage = Stage::new(&install.0.join(BINARIES[0])).unwrap();
        let mut files = ArchiveBinaries::new(&stage, "release");
        let name = format!("release/{}", BINARIES[0]);
        assert!(
            files
                .read_entry(name.as_bytes(), false, &mut &b"linked"[..])
                .is_err()
        );
        files
            .read_entry(name.as_bytes(), true, &mut &b"regular"[..])
            .unwrap();
        assert!(
            files
                .read_entry(name.as_bytes(), true, &mut &b"duplicate"[..])
                .is_err()
        );
        assert!(files.finish().is_err());
        assert_eq!(fs::read(stage.path.join(BINARIES[0])).unwrap(), b"regular");
    }

    fn busy() -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, "in use")
    }

    #[test]
    fn a_transient_failure_is_retried_until_it_clears() {
        let mut calls = 0;
        let result = retry_transient(
            || {
                calls += 1;
                if calls < 3 { Err(busy()) } else { Ok(calls) }
            },
            &[Duration::ZERO; 4],
            |_| true,
        );
        assert_eq!(result.unwrap(), 3);
    }

    #[test]
    fn a_failure_that_is_not_transient_is_returned_at_once() {
        let mut calls = 0;
        let err = retry_transient(
            || -> io::Result<()> {
                calls += 1;
                Err(io::Error::new(io::ErrorKind::NotFound, "gone"))
            },
            &[Duration::ZERO; 4],
            |_| false,
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(err.to_string(), "gone");
    }

    #[test]
    fn a_failure_that_never_clears_stops_after_the_delays_and_says_what_to_do() {
        let mut calls = 0;
        let err = retry_transient(
            || -> io::Result<()> {
                calls += 1;
                Err(busy())
            },
            &[Duration::ZERO; 3],
            |_| true,
        )
        .unwrap_err();
        assert_eq!(calls, 4);
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let text = err.to_string();
        assert!(text.starts_with("in use"), "{text}");
        assert!(
            text.contains("still in use or not writable after 4 attempts"),
            "{text}"
        );
    }

    #[test]
    fn only_sharing_lock_and_access_errors_count_as_a_transient_lock() {
        for code in [5, 32, 33] {
            assert!(is_transient_lock_code(code), "{code}");
        }
        for code in [2, 3, 17, 183] {
            assert!(!is_transient_lock_code(code), "{code}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn swap_waits_for_a_program_that_holds_the_installed_file_for_a_moment() {
        use std::os::windows::fs::OpenOptionsExt;
        let install = Scratch::new();
        for name in BINARIES {
            fs::write(install.0.join(name), format!("original {name}")).unwrap();
        }
        let mut stage = Stage::new(&install.0.join(BINARIES[0])).unwrap();
        let mut destinations = stage.destinations().unwrap();
        for dest in &destinations {
            fs::write(&dest.staged, b"new").unwrap();
        }
        // Share mode 0 is what a scanner holds: no rename or delete while it is open.
        // Opening the fresh file can itself meet a scanner, so wait for it too.
        let held = retry_transient(
            || {
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(install.0.join(BINARIES[0]))
            },
            &LOCK_RETRY_DELAYS,
            is_transient_lock,
        )
        .unwrap();
        let started = std::time::Instant::now();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        stage.swap(&mut destinations).unwrap();
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "the swap finished before the file was released"
        );
        releaser.join().unwrap();
        for name in BINARIES {
            assert_eq!(fs::read(install.0.join(name)).unwrap(), b"new");
        }
    }

    #[test]
    fn restores_the_original_pair_if_the_second_rename_fails() {
        let install = Scratch::new();
        for name in BINARIES {
            fs::write(install.0.join(name), format!("original {name}")).unwrap();
        }
        let mut stage = Stage::new(&install.0.join(BINARIES[0])).unwrap();
        let mut destinations = stage.destinations().unwrap();
        fs::write(&destinations[0].staged, b"new first binary").unwrap();
        assert!(stage.swap(&mut destinations).is_err());
        for name in BINARIES {
            assert_eq!(
                fs::read(install.0.join(name)).unwrap(),
                format!("original {name}").as_bytes()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_replace_a_symlink_to_a_file_outside_the_install() {
        let install = Scratch::new();
        let sibling = Scratch::new();
        let outside = sibling.0.join(BINARIES[0]);
        fs::write(&outside, b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, install.0.join(BINARIES[0])).unwrap();
        let stage = Stage::new(&install.0.join(BINARIES[0])).unwrap();
        let err = stage.destinations().err().unwrap();
        assert!(
            err.to_string()
                .contains("links outside the install directory")
        );
        assert_eq!(fs::read(&outside).unwrap(), b"outside");
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = env::temp_dir().join(format!(
                "ks-stage-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
