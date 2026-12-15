//! Offline inspection of locked dependency paths.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{
    lock::{Lock, LockedPackage},
    manifest::Manifest,
};

/// A package in the tree, with children omitted when the same package was already shown.
#[derive(Debug, Serialize)]
pub struct Node<'a> {
    /// Package name.
    pub name: &'a str,
    /// Version, if the lock has one.
    pub version: Option<String>,
    /// Full canonical source.
    pub source: &'a str,
    /// Abbreviated node following an earlier occurrence.
    pub repeated: bool,
    /// Locked dependencies in order.
    pub children: Vec<Node<'a>>,
}

/// Failure to select an unambiguous package from the lock.
pub enum SelectionError<'a> {
    /// More than one possible package.
    Ambiguous(Vec<&'a str>),
    /// No match, with package names in order of similarity.
    Missing(Vec<&'a str>),
    /// The package exists in the lock but has no chain from a direct dependency.
    Unreachable(&'a str),
}

type Key<'a> = (&'a str, &'a str);

fn key(package: &LockedPackage) -> Key<'_> {
    (&package.name, package.source.as_str())
}

/// Index an existing lock and the manifest roots.
pub struct Graph<'a> {
    roots: Vec<&'a LockedPackage>,
    packages: BTreeMap<Key<'a>, &'a LockedPackage>,
}

impl<'a> Graph<'a> {
    /// Read the graph without invoking the resolver.
    pub fn new(manifest: &Manifest, lock: &'a Lock) -> Self {
        let packages: BTreeMap<_, _> = lock.packages.iter().map(|p| (key(p), p)).collect();
        let roots = packages
            .values()
            .copied()
            .filter(|p| manifest.dependencies.contains_key(&p.name))
            .collect();
        Self { roots, packages }
    }

    fn children<'b>(
        &'b self,
        package: &'a LockedPackage,
    ) -> impl Iterator<Item = &'a LockedPackage> + 'b {
        package.dependencies.iter().filter_map(|dep| {
            self.packages
                .get(&(dep.name.as_str(), dep.source.as_str()))
                .copied()
        })
    }

    /// Expand all direct roots with repeat markers.
    pub fn tree(&self) -> Vec<Node<'a>> {
        let mut seen = BTreeSet::new();
        self.roots.iter().map(|p| self.node(p, &mut seen)).collect()
    }

    fn node(&self, package: &'a LockedPackage, seen: &mut BTreeSet<Key<'a>>) -> Node<'a> {
        let repeated = !seen.insert(key(package));
        Node {
            name: &package.name,
            version: package.version.as_ref().map(ToString::to_string),
            source: package.source.as_str(),
            repeated,
            children: if repeated {
                Vec::new()
            } else {
                self.children(package).map(|p| self.node(p, seen)).collect()
            },
        }
    }

    /// Find every simple chain ending at the named package or canonical source.
    pub fn why(&self, query: &str) -> Result<Vec<Vec<&'a LockedPackage>>, SelectionError<'a>> {
        let matches: Vec<_> = self
            .packages
            .values()
            .copied()
            .filter(|p| p.name == query || p.source.as_str() == query)
            .collect();
        let package = match matches.as_slice() {
            [] => {
                let mut names: Vec<_> = self.packages.keys().map(|(name, _)| *name).collect();
                names.dedup();
                names.sort_by_key(|name| distance(query, name));
                names.truncate(5);
                return Err(SelectionError::Missing(names));
            }
            [package] => *package,
            _ => {
                return Err(SelectionError::Ambiguous(
                    matches.iter().map(|p| p.source.as_str()).collect(),
                ));
            }
        };
        let mut chains = Vec::new();
        let mut path = Vec::new();
        for root in &self.roots {
            self.visit(root, key(package), &mut path, &mut chains);
        }
        if chains.is_empty() {
            return Err(SelectionError::Unreachable(&package.name));
        }
        Ok(chains)
    }

    fn visit(
        &self,
        package: &'a LockedPackage,
        target: Key<'a>,
        path: &mut Vec<&'a LockedPackage>,
        chains: &mut Vec<Vec<&'a LockedPackage>>,
    ) {
        if path.iter().any(|p| key(p) == key(package)) {
            return;
        }
        path.push(package);
        if key(package) == target {
            chains.push(path.clone());
        } else {
            for child in self.children(package) {
                self.visit(child, target, path, chains);
            }
        }
        path.pop();
    }
}

fn distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.bytes().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in right.bytes().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(a != b));
            diagonal = above;
        }
    }
    row[right.len()]
}
