use super::open_interpreter;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

fn elf_with_headers(interpreter: bool) -> Vec<u8> {
    let mut image = vec![0; if interpreter { 176 } else { 120 }];
    image[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    image[16] = 3; // ET_DYN
    image[20] = 1;
    image[32] = 64; // Program header table offset.
    image[54] = 56; // Program header size.
    image[56] = if interpreter { 2 } else { 1 };
    image[64] = 1; // PT_LOAD
    if interpreter {
        image[120] = 3; // PT_INTERP
    }
    image
}

fn put(path: &Path, bytes: &[u8], mode: u32) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn inferred_interpreter_requires_an_executable_loader() {
    let scratch = tempfile::tempdir().unwrap();
    let candidate = scratch.path().join("candidate");
    for (bytes, mode) in [
        (b"plain text".to_vec(), 0o700),
        (elf_with_headers(true), 0o700),
        (elf_with_headers(false), 0o600),
    ] {
        put(&candidate, &bytes, mode);
        assert!(open_interpreter(&candidate, &[]).is_none());
    }
    put(&candidate, &elf_with_headers(false), 0o700);
    assert!(open_interpreter(&candidate, &[]).is_some());
}

#[test]
fn inferred_interpreter_refuses_writable_paths_and_directories() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let writable = root.join("writable");
    fs::create_dir(&writable).unwrap();
    let loader = writable.join("loader");
    put(&loader, &elf_with_headers(false), 0o700);
    let alias = root.join("alias");
    symlink(&loader, &alias).unwrap();
    assert!(open_interpreter(&writable, &[]).is_none());
    assert!(open_interpreter(&loader, std::slice::from_ref(&writable)).is_none());
    assert!(open_interpreter(&alias, &[writable]).is_none());
}
