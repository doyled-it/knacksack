pub(super) const HEADER_LIMIT: usize = 64 * 1024;

/// Read the process interpreter from the bounded prefix of an ELF file.
pub(super) fn interpreter(image: &[u8]) -> Option<&[u8]> {
    let headers = program_headers(image)?;
    for header in headers.entries {
        let read = |offset, width| number(header, offset, width, headers.little_endian);
        if read(0, 4)? == 3 {
            // PT_INTERP holds a NUL-terminated pathname.
            let start = read(headers.p_offset, headers.word)?;
            let size = read(headers.p_filesz, headers.word)?;
            if !(2..=4096).contains(&size) {
                return None;
            }
            let path = headers
                .image
                .get(start..start.checked_add(size)?)?
                .strip_suffix(b"\0")?;
            return (!path.is_empty() && !path.contains(&0)).then_some(path);
        }
    }
    None
}

/// Check that a loader has loadable segments and needs no interpreter of its own.
#[cfg(target_os = "linux")]
pub(super) fn is_loader(image: &[u8]) -> bool {
    let Some(headers) = program_headers(image) else {
        return false;
    };
    let mut loadable = false;
    for header in headers.entries {
        match number(header, 0, 4, headers.little_endian) {
            Some(1) => loadable = true, // PT_LOAD
            Some(3) | None => return false,
            _ => {}
        }
    }
    loadable
}

struct ProgramHeaders<'a> {
    image: &'a [u8],
    entries: std::slice::ChunksExact<'a, u8>,
    little_endian: bool,
    word: usize,
    p_offset: usize,
    p_filesz: usize,
}

fn program_headers(image: &[u8]) -> Option<ProgramHeaders<'_>> {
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
    let read = |offset, width| number(image, offset, width, little_endian);
    if !matches!(read(16, 2)?, 2 | 3) || read(20, 4)? != 1 {
        return None;
    }
    let start = read(phoff, word)?;
    let count = read(phentsize + 2, 2)?;
    if read(phentsize, 2)? != entry_size {
        return None;
    }
    let headers = image.get(start..start.checked_add(count.checked_mul(entry_size)?)?)?;
    Some(ProgramHeaders {
        image,
        entries: headers.chunks_exact(entry_size),
        little_endian,
        word,
        p_offset,
        p_filesz,
    })
}

fn number(bytes: &[u8], offset: usize, width: usize, little_endian: bool) -> Option<usize> {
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
}
