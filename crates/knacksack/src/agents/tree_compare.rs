//! Runtime artifacts excluded only from installed-tree comparisons.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use crate::checksum::{
    Checksum, Domain, Entry, EntryKind, checksum, entries_from_dir, fold_package_path,
};

use super::{AdapterError, AgentEnv, PackageKind, build, marker::OwnedPackage, parts};

const PYCACHE: &str = "__pycache__";

/// Cache paths represented in the original, verified source tree.
#[derive(Clone, Default)]
pub(crate) struct SourceCaches(BTreeSet<String>);

impl SourceCaches {
    pub(crate) fn from_entries(entries: &[Entry]) -> Self {
        Self::from_paths(entries.iter().map(|entry| entry.path.as_str()))
    }

    pub(crate) fn from_paths<'a>(entries: impl IntoIterator<Item = &'a str>) -> Self {
        let mut paths = BTreeSet::new();
        for path in entries {
            let mut end = 0;
            for segment in path.split('/') {
                end += segment.len();
                if segment == PYCACHE {
                    paths.insert(path[..end].to_owned());
                    break;
                }
                end += 1;
            }
        }
        Self(paths)
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }
}

/// An observed tree and the directory information omitted by its checksum.
pub(crate) struct Tree {
    pub(crate) entries: Vec<Entry>,
    caches: BTreeMap<String, bool>,
}

impl Tree {
    pub(crate) fn read(root: &Path) -> io::Result<Self> {
        Self::with_entries(root, entries_from_dir(root)?)
    }

    pub(crate) fn with_entries(root: &Path, entries: Vec<Entry>) -> io::Result<Self> {
        Ok(Self {
            entries,
            caches: cache_folders(root)?,
        })
    }

    pub(crate) fn has_cache(&self) -> bool {
        !self.caches.is_empty()
    }

    /// Only this decision interprets runtime file names. A missing source
    /// leaves bytecode subject to the original, strict comparison.
    pub(crate) fn filter(&self, source: Option<&SourceCaches>, native_claude: bool) -> Filter {
        let mut filter = Filter {
            native_claude,
            ..Filter::default()
        };
        if let Some(source) = source {
            for (path, only_bytecode) in &self.caches {
                if native_claude && is_root_in_use_marker(path, EntryKind::File) {
                    continue;
                }
                if !source.0.contains(path) {
                    if *only_bytecode {
                        filter.skipped.insert(path.clone());
                    } else {
                        filter.unexpected_children = true;
                    }
                }
            }
        }
        filter
    }

    pub(crate) fn generated_filter(&self, env: &AgentEnv, package: &OwnedPackage) -> Filter {
        let source = if self.has_cache() {
            generated_source(env, package)
        } else {
            None
        };
        self.filter(source.as_ref(), false)
    }
}

#[derive(Default)]
pub(crate) struct Filter {
    pub(crate) skipped: BTreeSet<String>,
    pub(crate) unexpected_children: bool,
    native_claude: bool,
}

impl Filter {
    pub(crate) fn retains(&self, entry: &Entry) -> bool {
        if self.native_claude && is_root_in_use_marker(&entry.path, entry.kind) {
            return false;
        }
        !(entry.kind != EntryKind::Symlink
            && entry.path.rsplit_once('/').is_some_and(|(parent, name)| {
                name.ends_with(".pyc") && self.skipped.contains(parent)
            }))
    }
}

fn is_root_in_use_marker(path: &str, kind: EntryKind) -> bool {
    match path.strip_prefix(".in_use") {
        Some("") => kind != EntryKind::Symlink,
        Some(suffix) => suffix.starts_with('/'),
        None => false,
    }
}

fn cache_folders(root: &Path) -> io::Result<BTreeMap<String, bool>> {
    let mut caches = BTreeMap::new();
    if parts::is_link(&root.symlink_metadata()?) {
        return Ok(caches);
    }
    let mut dirs = vec![String::new()];
    while let Some(parent) = dirs.pop() {
        for child in fs::read_dir(root.join(&parent))? {
            let child = child?;
            if !child.file_type()?.is_dir() || (cfg!(windows) && parts::is_link(&child.metadata()?))
            {
                continue;
            }
            let name = child.file_name().into_string().map_err(|name| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("non-UTF-8 name {name:?}"),
                )
            })?;
            if name == ".git" {
                continue;
            }
            let relative = if parent.is_empty() {
                name.clone()
            } else {
                format!("{parent}/{name}")
            };
            // Other spellings such as __PYCACHE__ and .PYC count as real content.
            if name == PYCACHE {
                let mut children = fs::read_dir(child.path())?.peekable();
                if children.peek().is_none() {
                    continue;
                }
                let mut only_bytecode = true;
                for part in children {
                    let part = part?;
                    if !part.file_type()?.is_file()
                        || !part.file_name().as_encoded_bytes().ends_with(b".pyc")
                    {
                        only_bytecode = false;
                        break;
                    }
                }
                caches.insert(relative, only_bytecode);
            } else {
                dirs.push(relative);
            }
        }
    }
    Ok(caches)
}

pub(super) fn generated_source(env: &AgentEnv, package: &OwnedPackage) -> Option<SourceCaches> {
    let store = env.store.as_ref()?;
    let entries = store.verified_entries(&package.store_checksum).ok()?;
    let mut caches = SourceCaches::from_entries(&entries);
    let is_file = |name: &str| {
        let name = fold_package_path(name);
        entries
            .iter()
            .any(|entry| entry.kind != EntryKind::Symlink && fold_package_path(&entry.path) == name)
    };
    if !caches.0.is_empty() && build::package_kind(is_file) == PackageKind::BareSkill {
        caches.0 = caches
            .0
            .into_iter()
            .map(|path| format!("skills/{}/{path}", package.name))
            .collect();
    }
    Some(caches)
}

pub(crate) fn generated_checksum(
    env: &AgentEnv,
    path: &Path,
    package: &OwnedPackage,
) -> Result<(Option<Checksum>, BTreeSet<String>), AdapterError> {
    let mut tree = Tree::read(path).map_err(|error| AdapterError::io(path, error))?;
    let filter = tree.generated_filter(env, package);
    if filter.unexpected_children {
        return Ok((None, BTreeSet::new()));
    }
    tree.entries.retain(|entry| filter.retains(entry));
    let actual =
        checksum(Domain::Tree, &tree.entries).map_err(|error| AdapterError::io(path, error))?;
    Ok((Some(actual), filter.skipped))
}

#[cfg(test)]
mod tests {
    use crate::checksum::{Entry, EntryKind};

    #[test]
    fn source_cache_paths_cover_the_outermost_cache_directory() {
        use super::SourceCaches;
        let entries = [Entry {
            path: "a/__pycache__/b/__pycache__/x".into(),
            kind: EntryKind::File,
            bytes: b"source".to_vec(),
        }];
        assert_eq!(
            SourceCaches::from_entries(&entries).0,
            ["a/__pycache__".into()].into()
        );
    }

    fn bare_skill_source() -> (tempfile::TempDir, super::AgentEnv, super::OwnedPackage) {
        use super::*;
        use crate::agents::{DesiredPackage, Parts, ScopeId, env::FakeRunner};
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let mut env = AgentEnv::new(
            root.clone(),
            root.join("state"),
            std::sync::Arc::new(FakeRunner::new()),
        );
        let entries: Vec<_> = ["SKILL.md", "a/__pycache__/x.pyc"]
            .into_iter()
            .map(|path| Entry {
                path: path.into(),
                kind: EntryKind::File,
                bytes: Vec::new(),
            })
            .collect();
        let checksum = checksum(Domain::Tree, &entries).unwrap();
        let store = crate::store::Store::open(root.join("cache")).unwrap();
        let tree = store
            .add_tree(
                &entries,
                &checksum,
                crate::store::NamePolicy::Host,
                crate::store::Limits::default(),
            )
            .unwrap();
        env.store = Some(store);
        let package = DesiredPackage {
            sandbox: Default::default(),
            name: "demo".into(),
            version: None,
            source: crate::source::SourceId::path("demo").unwrap(),
            checksum,
            tree,
            without: Vec::new(),
            kind: PackageKind::BareSkill,
            parts: Parts::default(),
            approvals: Vec::new(),
        };
        let scope = ScopeId::global();
        let record =
            OwnedPackage::from_desired(&scope, &package, super::super::marker::KS_VERSION).unwrap();
        (scratch, env, record)
    }

    #[test]
    fn generated_source_maps_shipped_caches_into_the_bare_skill_wrapper() {
        use super::generated_source;
        let (_scratch, env, record) = bare_skill_source();
        assert_eq!(
            generated_source(&env, &record).unwrap().0,
            ["skills/demo/a/__pycache__".into()].into()
        );
    }

    #[test]
    fn generated_source_requires_a_verified_store_tree() {
        use super::generated_source;
        use std::fs;
        let (_scratch, mut env, record) = bare_skill_source();
        assert!(generated_source(&env, &record).is_some());
        let store = env.store.take().unwrap();
        assert!(generated_source(&env, &record).is_none());
        let tree = store.tree_path(&record.store_checksum);
        env.store = Some(store);
        let skill = tree.join("SKILL.md");
        fs::write(&skill, "altered").unwrap();
        assert!(generated_source(&env, &record).is_none());
        fs::write(&skill, []).unwrap();
        assert!(generated_source(&env, &record).is_some());

        let moved = env.home.join("moved-tree");
        fs::rename(&tree, &moved).unwrap();
        assert!(generated_source(&env, &record).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(moved, tree).unwrap();
            assert!(generated_source(&env, &record).is_none());
        }
    }

    #[test]
    fn runtime_file_rules() {
        use std::fs;

        let cases = [
            (
                "scripts/__pycache__/sample.pyc",
                EntryKind::File,
                false,
                true,
            ),
            (
                "scripts/__pycache__/sample.pyc",
                EntryKind::Executable,
                false,
                true,
            ),
            (
                "scripts/__pycache__/sample.pyc",
                EntryKind::File,
                true,
                false,
            ),
            ("scripts/sample.pyc", EntryKind::File, false, false),
            ("scripts/__pycache__", EntryKind::File, false, false),
            (
                "scripts/__pycache__/sample.txt",
                EntryKind::File,
                false,
                false,
            ),
            (
                "scripts/__pycache__/nested/sample.pyc",
                EntryKind::File,
                false,
                false,
            ),
            ("scripts/__pycache__", EntryKind::Symlink, false, false),
            (
                "scripts/__pycache__/sample.pyc",
                EntryKind::Symlink,
                false,
                false,
            ),
        ];
        for (name, kind, shipped, skipped) in cases {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if kind == EntryKind::Symlink {
                #[cfg(unix)]
                std::os::unix::fs::symlink("elsewhere", &path).unwrap();
                #[cfg(not(unix))]
                continue;
            } else {
                fs::write(&path, "fixture").unwrap();
                #[cfg(unix)]
                if kind == EntryKind::Executable {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
                }
            }
            let source = super::SourceCaches::from_entries(&if shipped {
                vec![Entry {
                    path: name.into(),
                    kind,
                    bytes: b"source".to_vec(),
                }]
            } else {
                Vec::new()
            });
            let tree = super::Tree::read(root.path()).unwrap();
            let filter = tree.filter(Some(&source), false);
            assert_eq!(
                tree.entries.iter().all(|entry| !filter.retains(entry)),
                skipped,
                "{name}, shipped={shipped}"
            );
            assert!(
                tree.entries
                    .iter()
                    .all(|entry| tree.filter(None, false).retains(entry))
            );
        }

        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("__pycache__/empty")).unwrap();
        let tree = super::Tree::read(root.path()).unwrap();
        assert!(
            tree.filter(Some(&Default::default()), false)
                .unexpected_children
        );
        assert!(!tree.filter(None, false).unexpected_children);

        fs::write(root.path().join(".in_use"), "marker").unwrap();
        let tree = super::Tree::read(root.path()).unwrap();
        let marker = tree
            .entries
            .iter()
            .find(|entry| entry.path == ".in_use")
            .unwrap();
        assert!(!tree.filter(None, true).retains(marker));
        assert!(tree.filter(None, false).retains(marker));

        fs::remove_file(root.path().join(".in_use")).unwrap();
        fs::create_dir_all(root.path().join(".in_use/__pycache__/nested")).unwrap();
        fs::remove_dir(root.path().join("__pycache__/empty")).unwrap();
        let tree = super::Tree::read(root.path()).unwrap();
        let source = Default::default();
        assert!(!tree.filter(Some(&source), true).unexpected_children);
        assert!(tree.filter(Some(&source), false).unexpected_children);
        assert!(tree.filter(Some(&source), true).skipped.is_empty());
    }
}
