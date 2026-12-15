//! Offline survey of approval changes across local package versions.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use knacksack_index::checksum::{Entry, entries_from_dir};
use knacksack_index::executable::{EntryFiles, ExecutableParts, executable_parts};
use semver::Version;

struct Sample {
    entries: Vec<Entry>,
    executable: ExecutableParts,
}

fn sample(path: &Path) -> Result<Sample, Box<dyn std::error::Error>> {
    let mut entries = entries_from_dir(path)?;
    entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let executable = executable_parts(&entries, &EntryFiles::new(&entries))?;
    Ok(Sample {
        entries,
        executable,
    })
}

fn directories(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for child in fs::read_dir(path)? {
        let child = child?;
        if child.file_type()?.is_dir() {
            paths.push(child.path());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn version(path: &Path) -> (Option<Version>, &Path) {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    (
        Version::parse(name.strip_prefix('v').unwrap_or(name)).ok(),
        path,
    )
}

fn digests(sample: &Sample) -> Vec<(&str, &str, [u8; 32])> {
    let mut parts: Vec<_> = sample
        .executable
        .parts
        .iter()
        .map(|part| (part.kind.as_str(), part.id.as_str(), part.digest))
        .collect();
    parts.sort_unstable();
    parts
}

#[derive(Default)]
struct Count {
    updates: usize,
    asks: usize,
}

#[test]
#[ignore = "requires KS_SURVEY_DIR with local package version folders"]
fn executable_parts_survey() {
    let root = PathBuf::from(
        std::env::var_os("KS_SURVEY_DIR").expect("set KS_SURVEY_DIR to <name>/<version> trees"),
    );
    let labels = [
        "nothing",
        "only markdown, version or other inert files",
        "script or other executable input",
    ];
    let mut counts: [Count; 3] = std::array::from_fn(|_| Count::default());
    let mut failures = 0;
    for package in directories(&root).expect("read survey root") {
        let mut versions = directories(&package).expect("read package versions");
        versions.sort_by(|a, b| version(a).cmp(&version(b)));
        let mut previous = None;
        for path in &versions {
            let current = match sample(path) {
                Ok(sample) => sample,
                Err(error) => {
                    failures += 1;
                    println!("{}: {error}", path.display());
                    previous = None;
                    continue;
                }
            };
            if let Some((old_path, old)) = &previous {
                let old: &Sample = old;
                let old_digests = digests(old);
                let new_digests = digests(&current);
                let parts_changed = old_digests != new_digests;
                let asks = new_digests
                    .iter()
                    .any(|part| old_digests.binary_search(part).is_err());
                let category = if old.entries == current.entries {
                    0
                } else if parts_changed
                    || old.executable.code_digest != current.executable.code_digest
                {
                    2
                } else {
                    1
                };
                counts[category].updates += 1;
                counts[category].asks += usize::from(asks);
                let old_path: &PathBuf = old_path;
                println!(
                    "{} to {}: {} (ask: {asks})",
                    old_path.display(),
                    path.display(),
                    labels[category]
                );
            }
            previous = Some((path.clone(), current));
        }
    }
    for (label, count) in labels.into_iter().zip(counts) {
        if count.updates == 0 {
            println!("{label}: no updates");
        } else {
            let rate = 100.0 * count.asks as f64 / count.updates as f64;
            println!("{label}: {}/{} ask ({rate:.1}%)", count.asks, count.updates);
        }
    }
    println!("Parse failures: {failures}");
}
