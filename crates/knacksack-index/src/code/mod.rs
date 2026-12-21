//! Deterministic, offline findings from package code. Each found item and
//! unfollowed site carries its file and line.

mod budget;
mod follow;
pub mod gaps;
mod js;
mod launch;
mod python;
mod shell;
mod tables;
mod types;

use crate::{
    checksum::Entry,
    executable::{ExecPart, ExecutableParts},
};

pub(crate) use budget::LimitReached;
#[doc(hidden)]
pub use budget::{Budget, MAX_INPUT_BYTES};
#[doc(hidden)]
pub use js::read_js;
#[doc(hidden)]
pub use launch::PRELOAD_ENV;
#[doc(hidden)]
pub use python::read_python;
pub(crate) use shell::{Edge, EmbeddedCode};
#[doc(hidden)]
pub use shell::{EdgeKind, Language, ReadOutput, read_shell};
pub use types::{CodeFindings, FilesSeen, Finding, Reason, Unfollowed};

// Bump when the same input can produce different findings or file evidence.
pub const READER_VERSION: u32 = 10;

/// Read a part from its verified definitions and the files in its digest reach.
pub fn read_part(entries: &[Entry], parts: &ExecutableParts, part: &ExecPart) -> CodeFindings {
    read_parts(entries, parts, &[part])
        .pop()
        .expect("one reading per requested part")
}

/// Read the requested parts in order, sharing file readings and a package budget.
///
/// After the package limit is reached, remaining parts list the limit in `unfollowed`.
/// The part that reaches the limit keeps the findings it already recorded.
pub fn read_parts(
    entries: &[Entry],
    parts: &ExecutableParts,
    requested: &[&ExecPart],
) -> Vec<CodeFindings> {
    follow::read_parts(entries, parts, requested)
}
