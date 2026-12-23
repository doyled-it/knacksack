use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

pub const PUBLIC_PREFIX: &str = "ed25519-public:";

pub fn check_directory(directory: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(directory)?;
    let mut missing = Vec::new();
    let mut existing = path.as_path();
    // Resolve the nearest existing ancestor so a symlink cannot hide a Git
    // checkout. Check the original path too, including symlinks out of Git.
    reject_git_ancestors(&path)?;
    loop {
        match fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some((name, parent)) = existing.file_name().zip(existing.parent()) else {
                    return Err(error);
                };
                missing.push(name);
                existing = parent;
            }
            Err(error) => return Err(error),
        }
    }
    let mut resolved = existing.canonicalize()?;
    reject_git_ancestors(&resolved)?;
    if !resolved.is_dir() {
        return Err(io::Error::other("the key path must be a directory"));
    }
    reject_git_repository(&resolved)?;
    if missing.is_empty() {
        require_private(&resolved)?;
    }
    resolved.extend(missing.into_iter().rev());
    Ok(resolved)
}

fn reject_git_repository(directory: &Path) -> io::Result<()> {
    let mut git = Command::new("git");
    for (name, _) in env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            git.env_remove(name);
        }
    }
    let Ok(output) = git
        .current_dir(directory)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .args(["rev-parse", "--is-inside-work-tree", "--is-bare-repository"])
        .output()
    else {
        return Ok(());
    };
    if output.status.success() {
        if output
            .stdout
            .split(|&byte| byte == b'\n')
            .any(|line| line == b"true")
        {
            return Err(io::Error::other(
                "the key directory is inside a Git repository",
            ));
        }
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut lines = stderr.trim().lines();
        if let Some(first) = lines.next()
            && (!first.starts_with("fatal: not a git repository") || lines.any(|line| {
                line != "Stopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set)."
            }))
        {
            return Err(io::Error::other(
                "Git could not decide whether the key directory is inside a repository",
            ));
        }
    }
    Ok(())
}

fn reject_git_ancestors(path: &Path) -> io::Result<()> {
    for parent in path.ancestors() {
        match fs::symlink_metadata(parent.join(".git")) {
            Ok(_) => {
                return Err(io::Error::other(
                    "the key directory is inside a Git work tree",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn create_directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[cfg(unix)]
fn require_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "the key path must be private to its owner",
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn require_private(_path: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "private key storage requires Unix permissions",
    ))
}

pub fn read_seed(path: &Path) -> io::Result<SigningKey> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("the seed must be a regular file"));
    }
    require_private(path)?;
    let text = Zeroizing::new(fs::read_to_string(path)?);
    let seed = decode_seed(&text).ok_or_else(|| io::Error::other("invalid Ed25519 seed file"))?;
    Ok(SigningKey::from_bytes(&seed))
}

pub fn decode_seed(text: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut seed = Zeroizing::new([0; 32]);
    (STANDARD.decode_slice(text.trim(), seed.as_mut()).ok() == Some(seed.len())).then_some(seed)
}

pub fn reject_seed_match(directories: &[&Path], public: &[u8; 32]) -> io::Result<()> {
    let configured = env::var_os("KS_REGISTRY_KEYS_DIR").filter(|path| !path.is_empty());
    for directory in directories
        .iter()
        .copied()
        .chain(configured.as_deref().map(Path::new))
    {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let path = entry?.path();
            if !path.extension().is_some_and(|ext| ext == "seed") {
                continue;
            }
            match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            }
            let text = match fs::read_to_string(path) {
                Ok(text) => Zeroizing::new(text),
                Err(error) if error.kind() == io::ErrorKind::InvalidData => continue,
                Err(error) => return Err(error),
            };
            if decode_seed(&text).is_some_and(|seed| &*seed == public) {
                return Err(io::Error::other("the public key looks like a seed"));
            }
        }
    }
    Ok(())
}

fn pending(path: &Path, text: &str) -> io::Result<tempfile::NamedTempFile> {
    let parent = path.parent().filter(|path| !path.as_os_str().is_empty());
    let cwd;
    let directory = match parent {
        Some(parent) => parent,
        None => {
            cwd = env::current_dir()?;
            &cwd
        }
    };
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    writeln!(file, "{text}")?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn write_new(path: &Path, text: &str) -> io::Result<()> {
    pending(path, text)?.persist_noclobber(path)?;
    Ok(())
}

pub fn write_key_pair(directory: &Path, id: &str) -> io::Result<String> {
    let mut seed = Zeroizing::new([0; 32]);
    getrandom::getrandom(seed.as_mut())
        .map_err(|_| io::Error::other("OS randomness is unavailable"))?;
    persist_key_pair(directory, id, &SigningKey::from_bytes(&seed))
}

fn persist_key_pair(directory: &Path, id: &str, signing_key: &SigningKey) -> io::Result<String> {
    require_private(directory)?;
    let seed_path = directory.join(format!("{id}.seed"));
    let public_path = directory.join(format!("{id}.pub"));
    for path in [&seed_path, &public_path] {
        match fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a key file already exists",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }

    let verifying_key = signing_key.verifying_key();
    if verifying_key.as_bytes() == signing_key.as_bytes() {
        return Err(io::Error::other("the public key looks like a seed"));
    }
    reject_seed_match(&[directory], verifying_key.as_bytes())?;
    let public = STANDARD.encode(verifying_key.as_bytes());

    let encoded_seed = Zeroizing::new(STANDARD.encode(signing_key.as_bytes()));
    let seed_file = pending(&seed_path, &encoded_seed)?;
    let public_file = pending(&public_path, &format!("{PUBLIC_PREFIX}{public}"))?;
    seed_file.persist_noclobber(&seed_path)?;
    if let Err(error) = public_file.persist_noclobber(&public_path) {
        fs::remove_file(seed_path)?;
        return Err(error.into());
    }
    Ok(public)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ed25519_dalek::SigningKey;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn private_directory() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            directory
                .path()
                .canonicalize()
                .unwrap()
                .ancestors()
                .all(|path| {
                    fs::symlink_metadata(path.join(".git"))
                        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
                })
        );
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        directory
    }

    #[test]
    fn rejects_a_generated_public_key_matching_a_seed_before_writing() {
        let directory = private_directory();
        let path = directory.path();
        let key = SigningKey::from_bytes(&[17; 32]);
        fs::write(
            path.join("other.seed"),
            STANDARD.encode(key.verifying_key().as_bytes()),
        )
        .unwrap();
        let error = persist_key_pair(path, "new", &key).unwrap_err();
        assert_eq!(error.to_string(), "the public key looks like a seed");
        assert!(!path.join("new.seed").exists());
        assert!(!path.join("new.pub").exists());
    }

    #[test]
    fn key_pair_is_private_and_never_overwrites_either_file() {
        let directory = private_directory();
        let path = directory.path();
        let public = write_key_pair(path, "example").unwrap();
        let seed_path = path.join("example.seed");
        let seed = fs::read_to_string(&seed_path).unwrap();
        assert_eq!(
            fs::metadata(&seed_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let secret: [u8; 32] = STANDARD.decode(seed.trim()).unwrap().try_into().unwrap();
        assert_eq!(
            public,
            STANDARD.encode(SigningKey::from_bytes(&secret).verifying_key().as_bytes())
        );
        assert_eq!(
            fs::read_to_string(path.join("example.pub")).unwrap().trim(),
            format!("{PUBLIC_PREFIX}{public}")
        );
        assert!(write_key_pair(path, "example").is_err());
        assert_eq!(fs::read_to_string(seed_path).unwrap(), seed);

        fs::write(path.join("orphan.pub"), "existing").unwrap();
        assert!(write_key_pair(path, "orphan").is_err());
        assert!(!path.join("orphan.seed").exists());
        assert_eq!(
            fs::read_to_string(path.join("orphan.pub")).unwrap(),
            "existing"
        );
    }
}
