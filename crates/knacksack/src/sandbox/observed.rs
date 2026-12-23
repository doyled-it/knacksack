//! Compare literal observations with declarations for doctor.

use std::path::{Component, Path, PathBuf};

pub(crate) use knacksack_index::code::read_parts;

/// Compare only absolute literal paths. Resolve existing ancestors so a symlink
/// or a spelling alias cannot make a granted write look like a denial.
pub(crate) fn outside_write_roots(name: &str, roots: &[&Path]) -> bool {
    let path = Path::new(name);
    if !path.is_absolute()
        || path.components().any(|part| part == Component::ParentDir)
        || matches!(
            name,
            "/dev/null" | "/dev/dtracehelper" | "/dev/stderr" | "/dev/stdout" | "/dev/tty"
        )
    {
        return false;
    }
    let canonical = |path: &Path| -> PathBuf {
        path.ancestors()
            .find_map(|ancestor| {
                let root = ancestor.canonicalize().ok()?;
                Some(root.join(path.strip_prefix(ancestor).ok()?))
            })
            .unwrap_or_else(|| path.to_owned())
    };
    let candidate = canonical(path);
    !roots
        .iter()
        .any(|root| candidate.starts_with(canonical(root)))
}
