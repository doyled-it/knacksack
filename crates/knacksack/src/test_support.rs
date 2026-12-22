//! Fixture generation for the Seatbelt integration tests.

use std::path::Path;

use crate::{
    agents::{
        Agent,
        build::{CommandRewrite, SandboxRewrite},
        parts,
    },
    powers::PowerTable,
};

/// Rewrite a fixture in place, giving every part for the selected agent the same powers.
pub fn rewrite_sandbox_fixture(dir: &Path, launcher: &Path, agent: Agent, table: &PowerTable) {
    let parts = parts::parse(dir).unwrap();
    let tables = parts
        .for_agent(agent)
        .cloned()
        .map(|part| (part, table.clone()))
        .collect();
    SandboxRewrite {
        launcher,
        tables: &tables,
        agent,
        codex_root: (agent == Agent::Codex).then_some(dir),
    }
    .rewrite(dir, &parts)
    .unwrap();
}
