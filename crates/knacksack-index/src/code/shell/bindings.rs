use std::collections::{BTreeMap, BTreeSet};

use super::{CodeFindings, Finding, Reason};

#[derive(Debug, Default)]
pub(in crate::code) struct Bindings {
    pub functions: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub(in crate::code) struct Ownership {
    pub variables: BTreeSet<String>,
    pub guards: BTreeSet<String>,
    pub functions: BTreeSet<String>,
}

impl Ownership {
    pub fn extend(&mut self, facts: &ShellFacts) {
        self.variables.extend(facts.variables.iter().cloned());
        self.guards.extend(facts.guards.iter().cloned());
        self.functions.extend(facts.functions.iter().cloned());
    }

    pub fn owns(
        &self,
        observation: &Observation,
        helpers: Option<&BTreeMap<String, usize>>,
    ) -> bool {
        let ObservationKind::Expansion { before_assignment } = observation.kind else {
            return false;
        };
        let name = &observation.fact.name;
        self.guards.contains(name)
            || (!before_assignment && self.variables.contains(name))
            || helpers
                .and_then(|helpers| helpers.get(name))
                .is_some_and(|site| *site < observation.site)
    }
}

#[derive(Debug, Default)]
pub(in crate::code) struct ShellFacts {
    pub bindings: Bindings,
    pub observations: Vec<Observation>,
    pub opaque_load: bool,
    pub variables: BTreeSet<String>,
    pub guards: BTreeSet<String>,
    pub functions: BTreeSet<String>,
    pub first_top_assignment: BTreeMap<String, usize>,
    pub helper_arguments: BTreeMap<String, BTreeMap<String, usize>>,
    site: usize,
}

impl ShellFacts {
    pub fn next_site(&mut self) -> usize {
        let site = self.site;
        self.site += 1;
        site
    }

    pub fn finish_expansions(&mut self) {
        for observation in &mut self.observations {
            if let ObservationKind::Expansion { before_assignment } = &mut observation.kind
                && *before_assignment
            {
                *before_assignment = self
                    .first_top_assignment
                    .get(&observation.fact.name)
                    .is_some_and(|site| observation.site < *site);
            }
        }
    }

    pub fn helper_assignments(&self, functions: &BTreeSet<String>) -> BTreeMap<String, usize> {
        let mut assignments = BTreeMap::new();
        for (program, arguments) in &self.helper_arguments {
            if functions.contains(program) {
                for (name, &site) in arguments {
                    let first = assignments.entry(name.clone()).or_insert(site);
                    *first = (*first).min(site);
                }
            }
        }
        assignments
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::code) enum ObservationKind {
    Expansion { before_assignment: bool },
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
            ObservationKind::Expansion { .. } => {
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
