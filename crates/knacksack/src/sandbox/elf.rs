pub(super) const HEADER_LIMIT: usize = 64 * 1024;

/// Read the process interpreter from the bounded prefix of an ELF file.
pub(super) fn interpreter(image: &[u8]) -> Option<&[u8]> {
    let image = &image[..image.len().min(HEADER_LIMIT)];
    if !image.starts_with(b"\x7fELF") || image.get(6) != Some(&1) {
        return None;
    }
    let little_endian = match image.get(5)? {
        1 => true,
        2 => false,
        _ => return None,
    };
    // Field offsets in the ELF header and in its program headers.
    let (word, phoff, phentsize, entry_size, p_offset, p_filesz) = match image.get(4)? {
        1 => (4, 28, 42, 32, 4, 16),
        2 => (8, 32, 54, 56, 8, 32),
        _ => return None,
    };
    let read = |bytes: &[u8], offset: usize, width: usize| {
        let bytes = bytes.get(offset..offset.checked_add(width)?)?;
        let mut raw = [0; 8];
        let value = if little_endian {
            raw[..width].copy_from_slice(bytes);
            u64::from_le_bytes(raw)
        } else {
            raw[8 - width..].copy_from_slice(bytes);
            u64::from_be_bytes(raw)
        };
        usize::try_from(value).ok()
    };

    if !matches!(read(image, 16, 2)?, 2 | 3) || read(image, 20, 4)? != 1 {
        return None;
    }
    let start = read(image, phoff, word)?;
    let count = read(image, phentsize + 2, 2)?;
    if read(image, phentsize, 2)? != entry_size {
        return None;
    }
    let headers = image.get(start..start.checked_add(count.checked_mul(entry_size)?)?)?;
    for header in headers.chunks_exact(entry_size) {
        if read(header, 0, 4)? == 3 {
            // PT_INTERP holds a NUL-terminated pathname.
            let start = read(header, p_offset, word)?;
            let size = read(header, p_filesz, word)?;
            if !(2..=4096).contains(&size) {
                return None;
            }
            let path = image
                .get(start..start.checked_add(size)?)?
                .strip_suffix(b"\0")?;
            return (!path.is_empty() && !path.contains(&0)).then_some(path);
        }
    }
    None
}
