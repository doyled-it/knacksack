use std::collections::BTreeSet;

use super::{CodeFindings, Finding, Reason};

#[derive(Debug, Default)]
pub(in crate::code) struct Bindings {
    pub variables: BTreeSet<String>,
    pub functions: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub(in crate::code) struct ShellFacts {
    pub bindings: Bindings,
    pub observations: Vec<Observation>,
    pub opaque_load: bool,
    site: usize,
}

impl ShellFacts {
    pub fn next_site(&mut self) -> usize {
        let site = self.site;
        self.site += 1;
        site
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::code) enum ObservationKind {
    Expansion,
    Invocation { unknown: bool },
}

#[derive(Clone, Debug)]
pub(in crate::code) struct Observation {
    pub fact: Finding,
    pub kind: ObservationKind,
    pub site: usize,
    pub scope: usize,
}

impl Observation {
    pub fn emit(self, findings: &mut CodeFindings, opaque_load: bool) {
        match self.kind {
            ObservationKind::Expansion => {
                findings.read_environment(&self.fact.name, &self.fact.file, self.fact.line);
            }
            ObservationKind::Invocation { unknown } => {
                if unknown {
                    findings.uncertain(Reason::UnknownProgram, &self.fact.file, self.fact.line);
                    if opaque_load {
                        return;
                    }
                }
                findings.programs.push(self.fact);
            }
        }
    }
}
