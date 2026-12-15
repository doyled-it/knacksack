//! Resolve link targets against the package entries without reading the filesystem.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::checksum::{Entry, EntryKind, fold_package_path};

/// Original paths of entries reachable through package symlinks.
pub(super) fn linked_paths(entries: &[Entry]) -> BTreeSet<&str> {
    let links = entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Symlink);
    if links.clone().next().is_none() {
        return BTreeSet::new();
    }
    let tree: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| (fold_package_path(&entry.path), entry))
        .collect();
    let targets: BTreeSet<_> = links.filter_map(|link| resolve(&tree, link)).collect();
    let mut paths = BTreeSet::new();
    for target in targets {
        if let Some(entry) = tree.get(&target) {
            paths.insert(entry.path.as_str());
        } else {
            paths.extend(descendants(&tree, &target).map(|(_, entry)| entry.path.as_str()));
        }
    }
    paths
}

fn descendants<'a, 'tree>(
    tree: &'tree BTreeMap<String, &'a Entry>,
    path: &str,
) -> impl Iterator<Item = (&'tree String, &'tree &'a Entry)> {
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    tree.range(prefix.clone()..)
        .take_while(move |(key, _)| key.starts_with(&prefix))
}

pub(super) fn resolve(tree: &BTreeMap<String, &Entry>, link: &Entry) -> Option<String> {
    let path = fold_package_path(&link.path);
    let mut current = path
        .rsplit_once('/')
        .map_or_else(String::new, |(parent, _)| parent.to_owned());
    let mut pending: VecDeque<_> = link_target(link)?.split('/').collect();
    let mut remaining_links = 39_u8;
    while let Some(segment) = pending.pop_front() {
        if tree.contains_key(&current) {
            return None;
        }
        match segment {
            "" | "." => (),
            ".." => {
                if current.is_empty() {
                    return None;
                }
                pop_component(&mut current);
            }
            name => {
                if !current.is_empty() {
                    current.push('/');
                }
                current.push_str(&fold_package_path(name));
                match tree.get(&current) {
                    Some(entry) if entry.kind == EntryKind::Symlink => {
                        remaining_links = remaining_links.checked_sub(1)?;
                        for segment in link_target(entry)?.rsplit('/') {
                            pending.push_front(segment);
                        }
                        pop_component(&mut current);
                    }
                    Some(_) => (),
                    None if descendants(tree, &current).next().is_some() => (),
                    None => return None,
                }
            }
        }
    }
    Some(current)
}

fn link_target(entry: &Entry) -> Option<&str> {
    let target = std::str::from_utf8(&entry.bytes).ok()?;
    if target.is_empty()
        || target.starts_with('/')
        || target.contains(['\\', '\0'])
        || matches!(target.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', ..])
    {
        return None;
    }
    Some(target)
}

fn pop_component(path: &mut String) {
    path.truncate(path.rfind('/').unwrap_or(0));
}
