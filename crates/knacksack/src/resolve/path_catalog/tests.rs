use std::fs;

use super::PathCatalog;
use crate::{
    git::Commit,
    resolve::{
        catalog::CatalogError,
        model::SourceRef,
        version::{CommitId, V},
    },
    source::SourceId,
};

fn source(path: &str) -> SourceRef {
    SourceRef {
        id: SourceId::path(path).unwrap(),
        fetch: None,
        registry: None,
        via_marketplace: None,
        marketplace_fetch: None,
    }
}

#[test]
fn path_placeholder_round_trips_through_a_commit() {
    let placeholder = CommitId::path_placeholder();
    assert_eq!(placeholder.as_str(), "0".repeat(40));
    let parsed: Commit = placeholder.as_str().parse().unwrap();
    assert_eq!(CommitId::from(&parsed), placeholder);
    assert!(placeholder.is_path_placeholder());
    assert!(!CommitId::from(&"a".repeat(40).parse::<Commit>().unwrap()).is_path_placeholder());
}

#[test]
fn path_candidates_require_a_directory() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("package")).unwrap();
    fs::write(temp.path().join("file"), "").unwrap();
    let catalog = PathCatalog::new(temp.path().to_owned());
    let candidates = catalog.candidates(&source("package")).unwrap();
    assert!(candidates.tagged.is_empty());
    let default = candidates.default.unwrap();
    assert_eq!(default.v, V::Fixed(CommitId::path_placeholder()));
    assert!(default.commit.is_path_placeholder());
    for path in ["absent", "file"] {
        assert!(matches!(
            catalog.candidates(&source(path)),
            Err(CatalogError::Candidate { .. })
        ));
    }
}

#[cfg(unix)]
#[test]
fn path_candidates_reject_a_symlink_outside_the_manifest_folder() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).unwrap();
    let error = PathCatalog::new(root.path().to_owned())
        .candidates(&source("escape"))
        .unwrap_err();
    assert!(matches!(error, CatalogError::Candidate { .. }));
    assert!(error.to_string().contains("escapes"));
}
