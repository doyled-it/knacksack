//! Deterministic, offline readings of package code.

mod budget;
mod follow;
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

pub use budget::{Budget, LimitReached, MAX_INPUT_BYTES};
pub use js::read_js;
pub use python::read_python;
pub use shell::{Edge, EdgeKind, EmbeddedCode, Language, ReadOutput, read_shell};
pub use types::{Answer, Answers, CodeFindings, FilesSeen, Finding, Question, Reason, Unfollowed};

pub const READER_VERSION: u32 = 1;

/// Read a part from its verified definitions and the files in its digest reach.
pub fn read_part(entries: &[Entry], parts: &ExecutableParts, part: &ExecPart) -> CodeFindings {
    follow::read_part(entries, parts, part)
}
