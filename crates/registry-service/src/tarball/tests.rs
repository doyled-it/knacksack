use std::io::Cursor;

use flate2::{Compression, write::GzEncoder};
use knacksack_index::checksum::{Domain, checksum, entries_from_dir};
use tar::{Builder, Header};

use super::*;

fn fixture(build: impl FnOnce(&mut Builder<GzEncoder<Vec<u8>>>)) -> Vec<u8> {
    let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    build(&mut tar);
    tar.into_inner().unwrap().finish().unwrap()
}

fn file(tar: &mut Builder<GzEncoder<Vec<u8>>>, path: &str, mode: u32, bytes: &[u8]) {
    let mut header = Header::new_gnu();
    header.set_mode(mode);
    header.set_size(bytes.len() as u64);
    tar.append_data(&mut header, path, Cursor::new(bytes))
        .unwrap();
}

fn raw(tar: &mut Builder<GzEncoder<Vec<u8>>>, path: &[u8], kind: tar::EntryType, link: &[u8]) {
    let mut header = Header::new_gnu();
    header.as_mut_bytes()[..path.len()].copy_from_slice(path);
    header.as_mut_bytes()[157..157 + link.len()].copy_from_slice(link);
    header.set_entry_type(kind);
    header.set_mode(0o644);
    header.set_size(0);
    header.set_cksum();
    tar.append(&header, &[][..]).unwrap();
}

fn error_kind(bytes: &[u8], subdir: Option<&str>, limits: &TarballLimits) -> TarballErrorKind {
    read_tarball(bytes, subdir, limits).unwrap_err().kind()
}

#[test]
fn stream_caps_compressed_and_inflated_bytes() {
    let gz = fixture(|tar| file(tar, "repo-commit/large", 0o644, &vec![0; 1024 * 1024]));
    let limits = TarballLimits {
        max_tarball_bytes: gz.len() - 1,
        ..Default::default()
    };
    assert_eq!(
        error_kind(&gz, None, &limits),
        TarballErrorKind::CompressedSize
    );
    let limits = TarballLimits {
        max_inflated_bytes: 4096,
        ..Default::default()
    };
    assert_eq!(
        error_kind(&gz, None, &limits),
        TarballErrorKind::InflatedSize
    );
}

#[test]
fn caps_inflated_padding_and_validates_gzip_trailer() {
    use std::io::Write;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&[0; 16_384]).unwrap();
    let gz = encoder.finish().unwrap();
    let limits = TarballLimits {
        max_inflated_bytes: 4096,
        ..Default::default()
    };
    assert_eq!(
        error_kind(&gz, None, &limits),
        TarballErrorKind::InflatedSize
    );
    let mut gz = fixture(|tar| file(tar, "root/file", 0o644, b"data"));
    let end = gz.len();
    gz[end - 8] ^= 1;
    assert_eq!(
        error_kind(&gz, None, &Default::default()),
        TarballErrorKind::Archive
    );
}

#[test]
fn caps_entry_count_including_unselected_entries() {
    let gz = fixture(|tar| {
        for index in 0..30 {
            file(tar, &format!("root/other/{index}"), 0o644, b"");
        }
    });
    let limits = TarballLimits {
        max_entries: 10,
        ..Default::default()
    };
    assert_eq!(
        error_kind(&gz, Some("package"), &limits),
        TarballErrorKind::EntryCount
    );
}

#[test]
fn caps_path_length_and_depth() {
    let gz = fixture(|tar| file(tar, &format!("root/{}", "a".repeat(256)), 0o644, b""));
    assert_eq!(
        error_kind(&gz, None, &Default::default()),
        TarballErrorKind::NameLength
    );
    let gz = fixture(|tar| file(tar, &format!("root/{}file", "a/".repeat(16)), 0o644, b""));
    assert_eq!(
        error_kind(&gz, None, &Default::default()),
        TarballErrorKind::Depth
    );
}

#[test]
fn rejects_forbidden_paths_and_multiple_roots() {
    for path in [
        b"/root/file".as_slice(),
        b"root/../file",
        b"root/.git/file",
        b"root/dir\\file",
        b"root/\xff",
        b"root/C:/file",
    ] {
        let gz = fixture(|tar| raw(tar, path, tar::EntryType::Regular, b""));
        assert_eq!(
            error_kind(&gz, None, &Default::default()),
            TarballErrorKind::Path,
            "{path:?}"
        );
    }
    let gz = fixture(|tar| {
        file(tar, "root/file", 0o644, b"");
        file(tar, "other/file", 0o644, b"");
    });
    assert_eq!(
        error_kind(&gz, None, &Default::default()),
        TarballErrorKind::Path
    );
}

#[test]
fn rejects_colliding_paths_and_file_parents() {
    for (first, second) in [
        ("root/A", "root/a"),
        ("root/A/x", "root/a/y"),
        ("root/a", "root/a/x"),
        ("root/straße", "root/STRASSE"),
    ] {
        let gz = fixture(|tar| {
            file(tar, first, 0o644, b"");
            file(tar, second, 0o644, b"");
        });
        assert_eq!(
            error_kind(&gz, None, &Default::default()),
            TarballErrorKind::DuplicatePath
        );
    }
}

#[test]
fn accepts_git_commit_metadata_and_counts_it_towards_archive_limits() {
    let gz = fixture(|tar| {
        let comment = b"52 comment=0123456789abcdef0123456789abcdef01234567\n";
        let mut header = Header::new_ustar();
        header.set_path("pax_global_header").unwrap();
        header.set_entry_type(tar::EntryType::XGlobalHeader);
        header.set_size(comment.len() as u64);
        header.set_cksum();
        tar.append(&header, &comment[..]).unwrap();
        raw(tar, b"root/", tar::EntryType::Directory, b"");
        file(tar, "root/file", 0o644, b"content");
    });
    let entries = read_tarball(&gz, None, &Default::default()).unwrap();
    assert_eq!(entries[0].path, "file");
    let limits = TarballLimits {
        max_entries: 2,
        ..Default::default()
    };
    assert_eq!(error_kind(&gz, None, &limits), TarballErrorKind::EntryCount);
}

#[test]
fn rejects_unsupported_entry_types() {
    for kind in [
        tar::EntryType::Link,
        tar::EntryType::Char,
        tar::EntryType::Block,
        tar::EntryType::Fifo,
    ] {
        let gz = fixture(|tar| raw(tar, b"root/device", kind, b"file"));
        assert_eq!(
            error_kind(&gz, None, &Default::default()),
            TarballErrorKind::EntryType
        );
    }
}

#[test]
fn keeps_symlinks_inside_the_selected_package() {
    for target in [
        b"../outside".as_slice(),
        b"/outside",
        b"x/../../outside",
        b"C:/outside",
    ] {
        let gz = fixture(|tar| raw(tar, b"root/sub/link", tar::EntryType::Symlink, target));
        assert_eq!(
            error_kind(&gz, Some("sub"), &Default::default()),
            TarballErrorKind::Symlink
        );
    }
    let gz = fixture(|tar| {
        raw(
            tar,
            b"root/sub/deep/link",
            tar::EntryType::Symlink,
            b"../inside",
        )
    });
    let entries = read_tarball(&gz, Some("./sub/"), &Default::default()).unwrap();
    assert_eq!(entries[0].path, "deep/link");
    assert_eq!(entries[0].kind, EntryKind::Symlink);
    assert_eq!(entries[0].bytes, b"../inside");
    assert_eq!(
        error_kind(&gz, Some("../sub"), &Default::default()),
        TarballErrorKind::Path
    );
}

#[test]
fn matches_the_checksum_of_the_same_tree_on_disk() {
    use std::fs;
    let gz = fixture(|tar| {
        file(
            tar,
            "root/tools/tool",
            if cfg!(unix) { 0o755 } else { 0o644 },
            b"program",
        );
        file(tar, "root/tools/readme", 0o644, b"notes");
        file(tar, "root/toolshed/outside", 0o644, b"excluded");
        #[cfg(unix)]
        raw(tar, b"root/tools/link", tar::EntryType::Symlink, b"tool");
    });
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tool"), b"program").unwrap();
    fs::write(dir.path().join("readme"), b"notes").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        fs::set_permissions(dir.path().join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        symlink("tool", dir.path().join("link")).unwrap();
    }
    let disk = entries_from_dir(dir.path()).unwrap();
    let entries = read_tarball(&gz, Some("tools"), &Default::default()).unwrap();
    assert_eq!(
        checksum(Domain::Tree, &entries).unwrap(),
        checksum(Domain::Tree, &disk).unwrap()
    );
}
