//! Offline survey of approval changes across local package versions.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use knacksack_index::checksum::{Entry, entries_from_dir};
use knacksack_index::executable::{EntryFiles, ExecutableParts, executable_parts, is_inert_update};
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Category {
    Nothing,
    Inert,
    Code,
}

impl Category {
    const ALL: [Self; 3] = [Self::Nothing, Self::Inert, Self::Code];

    fn label(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Inert => "version or inert only",
            Self::Code => "code",
        }
    }
}

fn classify(before: &[Entry], after: &[Entry]) -> Category {
    if before == after {
        Category::Nothing
    } else if is_inert_update(before, after).unwrap_or(false) {
        Category::Inert
    } else {
        Category::Code
    }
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
    let mut counts: [Count; 3] = std::array::from_fn(|_| Count::default());
    let mut failures = 0;
    for package in directories(&root).expect("read survey root") {
        let mut package_failures = 0;
        let mut versions = directories(&package).expect("read package versions");
        versions.sort_by(|a, b| version(a).cmp(&version(b)));
        let mut previous = None;
        for path in &versions {
            let current = match sample(path) {
                Ok(sample) => sample,
                Err(error) => {
                    package_failures += 1;
                    println!("{}: {error}", path.display());
                    previous = None;
                    continue;
                }
            };
            if let Some((old_path, old)) = &previous {
                let old: &Sample = old;
                let asks = digests(old) != digests(&current);
                let category = classify(&old.entries, &current.entries);
                counts[category as usize].updates += 1;
                counts[category as usize].asks += usize::from(asks);
                let old_path: &PathBuf = old_path;
                println!(
                    "{} to {}: {} (ask: {asks})",
                    old_path.display(),
                    path.display(),
                    category.label()
                );
            }
            previous = Some((path.clone(), current));
        }
        failures += package_failures;
        println!(
            "{}: {package_failures} parse failures",
            package.file_name().unwrap().to_string_lossy()
        );
    }
    for (category, count) in Category::ALL.into_iter().zip(counts) {
        let label = category.label();
        if count.updates == 0 {
            println!("{label}: 0/0 ask (no updates)");
        } else {
            let rate = 100.0 * count.asks as f64 / count.updates as f64;
            println!("{label}: {}/{} ask ({rate:.1}%)", count.asks, count.updates);
        }
    }
    println!("Parse failures: {failures}");
}

#[test]
fn classifies_tree_changes_independently_of_approval_digests() {
    use knacksack_index::checksum::EntryKind;
    let file = |path: &str, text: &str| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().into(),
    };
    let before = [file(
        ".claude-plugin/plugin.json",
        r#"{"version":"1","hooks":{}}"#,
    )];
    assert_eq!(classify(&before, &before), Category::Nothing);
    let mut after = vec![
        file(
            ".claude-plugin/plugin.json",
            r#"{"version":"2","dependencies":["tool"],"hooks":{}}"#,
        ),
        file("README.md", "body"),
        file("LICENSE-MIT", "license"),
    ];
    assert_eq!(classify(&before, &after), Category::Inert);
    after[2] = file("requirements.txt", "example==1");
    assert_eq!(classify(&before, &after), Category::Code);

    after = before.to_vec();
    after[0] = file(
        ".claude-plugin/plugin.json",
        r#"{"version":"1","hooks":{"Stop":[]}}"#,
    );
    assert_eq!(classify(&before, &after), Category::Code);

    let mut link = file("read", "README.md");
    link.kind = EntryKind::Symlink;
    let mut target = file("README.md", "before");
    let before = [link.clone(), target.clone()];
    target.bytes = b"after".to_vec();
    assert_eq!(classify(&before, &[link, target]), Category::Code);
}

#[test]
fn classifies_named_inert_candidates_as_code() {
    use knacksack_index::checksum::EntryKind;
    let file = |path: &str, text: &str| Entry {
        path: path.into(),
        kind: EntryKind::File,
        bytes: text.as_bytes().into(),
    };
    let mut before = [
        file(
            "hooks/hooks.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"sh NOTICE"}]}]}}"#,
        ),
        file("docs/NOTICE", "before"),
        file(
            ".claude-plugin/plugin.json",
            r#"{"description":"README.md"}"#,
        ),
        file("README.md", "before"),
    ];
    let mut after = before.clone();
    after[1].bytes = b"after".to_vec();
    assert_eq!(classify(&before, &after), Category::Code);

    after[1] = before[1].clone();
    after[3].bytes = b"after".to_vec();
    assert_eq!(classify(&before, &after), Category::Inert);

    let remainder = r#"{"future":{"args":["Read README.md"]}}"#;
    before[2].bytes = remainder.into();
    after[2] = before[2].clone();
    assert_eq!(classify(&before, &after), Category::Code);
}
