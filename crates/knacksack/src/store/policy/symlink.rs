//! Resolve relative symlink targets against package entries and disk names.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;

use crate::checksum::Entry;
#[cfg(unix)]
use crate::checksum::EntryKind;

use super::{StoreError, starts_at_root};

const MAX_LINKS: usize = 40;

/// Recheck symlinks using native filename lookup in case a target uses a
/// different spelling from the link that the filesystem resolves it to.
pub(in crate::store) fn check_disk_symlinks(
    root: &Path,
    entries: &[Entry],
) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        use std::fs;
        use std::io::ErrorKind;
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        for entry in entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Symlink)
        {
            check_target(entry, |path| {
                let path = root.join(std::ffi::OsStr::from_bytes(path));
                match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_symlink() => fs::read_link(&path)
                        .map(|target| Some(Cow::Owned(target.into_os_string().into_vec())))
                        .map_err(|error| StoreError::io("read extracted symlink", &path, error)),
                    Ok(_) => Ok(None),
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::NotFound | ErrorKind::NotADirectory
                        ) =>
                    {
                        Ok(None)
                    }
                    Err(error) => Err(StoreError::io(
                        "check extracted symlink target",
                        &path,
                        error,
                    )),
                }
            })?;
        }
    }
    #[cfg(not(unix))]
    let _ = (root, entries);
    Ok(())
}

pub(super) fn check_target<'a>(
    entry: &Entry,
    lookup: impl Fn(&[u8]) -> Result<Option<Cow<'a, [u8]>>, StoreError>,
) -> Result<(), StoreError> {
    let mut path = entry.path.as_bytes().to_vec();
    let mut resolver = Resolver {
        origin: &entry.path,
        followed: 0,
        active: HashSet::new(),
        lookup,
    };
    resolver.follow(&entry.bytes, &mut path)
}

struct Resolver<'a, F> {
    origin: &'a str,
    followed: usize,
    active: HashSet<Vec<u8>>,
    lookup: F,
}

impl<'a, F> Resolver<'_, F>
where
    F: Fn(&[u8]) -> Result<Option<Cow<'a, [u8]>>, StoreError>,
{
    fn follow(&mut self, target: &[u8], path: &mut Vec<u8>) -> Result<(), StoreError> {
        if target.is_empty() {
            return Err(self.error("empty target"));
        }
        if target.contains(&0) {
            return Err(self.error("NUL byte in target"));
        }
        if starts_at_root(target)
            || matches!(target, [b'\\', b'\\', ..] | [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..])
        {
            return Err(self.error("absolute target"));
        }
        if self.active.contains(path) {
            return Err(self.error("target loops"));
        }
        if self.followed == MAX_LINKS {
            return Err(self.error("target exceeds 40 symlinks"));
        }
        self.followed += 1;
        let link = path.clone();
        self.active.insert(link.clone());
        pop_component(path);
        self.resolve_segments(target, path)?;
        self.active.remove(&link);
        Ok(())
    }

    fn resolve_segments(&mut self, target: &[u8], path: &mut Vec<u8>) -> Result<(), StoreError> {
        for segment in target.split(|&byte| byte == b'/') {
            match segment {
                b"" | b"." => (),
                b".." if path.is_empty() => {
                    return Err(self.error("target leaves the package root"));
                }
                b".." => pop_component(path),
                _ => {
                    if !path.is_empty() {
                        path.push(b'/');
                    }
                    path.extend_from_slice(segment);
                    if let Some(target) = (self.lookup)(path)? {
                        self.follow(&target, path)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn error(&self, rule: &str) -> StoreError {
        StoreError::new(
            format!("invalid package symlink {} ({rule})", self.origin),
            format!("cannot safely resolve the symlink target: {rule}"),
            "ask the package author to fix the target and publish a corrected version",
        )
    }
}

fn pop_component(path: &mut Vec<u8>) {
    path.truncate(path.iter().rposition(|&byte| byte == b'/').unwrap_or(0));
}
