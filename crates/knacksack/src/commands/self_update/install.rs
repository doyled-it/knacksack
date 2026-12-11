use std::env;
use std::fs::{self, DirBuilder, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[cfg(windows)]
const BINARIES: [&str; 2] = ["ks.exe", "knacksack.exe"];
#[cfg(not(windows))]
const BINARIES: [&str; 2] = ["ks", "knacksack"];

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
    let cargo_bins: Vec<_> = [cargo_home, default_cargo]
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
    preserve: bool,
}

impl Stage {
    pub(super) fn new(dir: &Path) -> io::Result<Self> {
        let dir = dir.canonicalize()?;
        let path = dir.join(".knacksack-update");
        let builder = DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        // Creating the directory exclusively also serializes concurrent updates.
        builder.create(&path).map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(
                    err.kind(),
                    format!(
                        "an update is active or was interrupted at {}",
                        path.display()
                    ),
                )
            } else {
                err
            }
        })?;
        Ok(Self {
            dir,
            path,
            preserve: false,
        })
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
        let path = self.dir.join(name);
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

    pub(super) fn swap(&mut self, destinations: &[Destination; 2]) -> io::Result<()> {
        #[cfg(windows)]
        for dest in destinations {
            remove_if_present(&dest.backup)?;
        }
        #[cfg(not(windows))]
        for dest in destinations {
            dest.backup_original()?;
        }
        let mut applied = Vec::new();
        for dest in destinations {
            #[cfg(windows)]
            if dest.original.is_some() {
                if let Err(err) = fs::rename(&dest.path, &dest.backup) {
                    return Err(self.rollback(applied, dest, err));
                }
            }
            if let Err(err) = fs::rename(&dest.staged, &dest.path) {
                #[cfg(windows)]
                if dest.original.is_some() {
                    applied.push(dest);
                }
                return Err(self.rollback(applied, dest, err));
            }
            applied.push(dest);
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
                fs::rename(&dest.backup, &dest.path)
            } else {
                fs::remove_file(&dest.path)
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
pub(super) fn clean_old_if_idle(dir: &Path) {
    let backups = BINARIES.map(|name| dir.join(format!("{name}.old")));
    if backups.iter().any(|path| path.symlink_metadata().is_ok()) {
        if let Ok(_stage) = Stage::new(dir) {
            for backup in backups {
                let _ = remove_if_present(&backup);
            }
        }
    }
}

#[cfg(windows)]
fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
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
    let mut files = ArchiveBinaries::new(stage, folder);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name_raw().to_vec();
        let regular = entry.is_file() && !entry.is_symlink();
        files.read_entry(&name, regular, &mut entry)?;
    }
    files.finish()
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
    let name = std::str::from_utf8(raw_name)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let normalized = name.strip_suffix('/').unwrap_or(name);
    if normalized.contains(['\\', ':', '\0'])
        || normalized
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsafe archive path {name:?}"),
        ));
    }
    let file = name
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'));
    Ok(BINARIES.iter().position(|&binary| file == Some(binary)))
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
        }
        assert_eq!(binary_entry(b"release/README.md", folder).unwrap(), None);
        assert_eq!(binary_entry(b"release/", folder).unwrap(), None);
        for invalid in [
            "/release/ks",
            "release/../ks",
            "../outside",
            r"release\ks",
            "C:/release/ks",
        ] {
            assert!(
                binary_entry(invalid.as_bytes(), folder).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn requires_two_distinct_nonempty_regular_files() {
        let install = Scratch::new();
        let stage = Stage::new(&install.0).unwrap();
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

    #[test]
    fn restores_the_original_pair_if_the_second_rename_fails() {
        let install = Scratch::new();
        for name in BINARIES {
            fs::write(install.0.join(name), format!("original {name}")).unwrap();
        }
        let mut stage = Stage::new(&install.0).unwrap();
        let destinations = stage.destinations().unwrap();
        fs::write(&destinations[0].staged, b"new first binary").unwrap();
        assert!(stage.swap(&destinations).is_err());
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
        let stage = Stage::new(&install.0).unwrap();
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
