//! Identify packages for which an adapter has no loadable components.

use std::{fs, path::Path};

use super::{Agent, Parts};

/// Apply a deliberately narrow Codex skip rule for agent-only plugins.
/// Allow the two plugin manifest directories, Codex's repo-local marketplace
/// descriptor at `.agents/plugins/marketplace.json`, and root packaging files.
/// Documentation prefixes are case-insensitive. Other content or any unreadable
/// entry leaves the package loadable.
pub fn loadable(agent: Agent, tree: &Path, parts: &Parts) -> bool {
    if agent != Agent::Codex
        || parts.agents.is_empty()
        || !parts.skills.is_empty()
        || !parts.commands.is_empty()
        || parts.for_agent(agent).next().is_some()
    {
        return true;
    }

    !only_entries(tree, |entry| {
        let name = entry.file_name();
        let Ok(kind) = entry.file_type() else {
            return false;
        };
        match name.to_str() {
            Some("agents" | ".claude-plugin" | ".codex-plugin") => kind.is_dir(),
            Some(".agents") => {
                kind.is_dir()
                    && only_entries(&entry.path(), |entry| {
                        entry.file_name() == "plugins"
                            && entry.file_type().is_ok_and(|kind| kind.is_dir())
                            && only_entries(&entry.path(), |entry| {
                                entry.file_name() == "marketplace.json"
                                    && entry.file_type().is_ok_and(|kind| kind.is_file())
                            })
                    })
            }
            Some(name) => {
                let uppercase = name.to_ascii_uppercase();
                kind.is_file()
                    && (name == "ks.toml"
                        || ["README", "LICENSE", "CHANGELOG"]
                            .iter()
                            .any(|prefix| uppercase.starts_with(prefix)))
            }
            None => false,
        }
    })
}

fn only_entries(path: &Path, allowed: impl Fn(fs::DirEntry) -> bool) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| entries.all(|entry| entry.is_ok_and(&allowed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{PartId, parts};
    use crate::lock::ApprovalKind;

    #[test]
    fn only_agent_definitions_and_packaging_files_are_skippable() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        for (file, bytes) in [
            ("agents/review.md", "Review changes.\n"),
            (".claude-plugin/plugin.json", "{}"),
            (".codex-plugin/plugin.json", "{}"),
            (".agents/plugins/marketplace.json", "{}"),
            ("readme.md", ""),
            ("License-APACHE", ""),
            ("ChangeLog.txt", ""),
            ("ks.toml", ""),
        ] {
            let path = tree.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let agents = parts::parse(tree).unwrap();
        assert!(!loadable(Agent::Codex, tree, &agents));
        assert!(loadable(Agent::Claude, tree, &agents));
        for with_other_parts in [
            Parts {
                skills: vec!["fixture-skill".into()],
                ..agents.clone()
            },
            Parts {
                commands: vec!["fixture-command".into()],
                ..agents.clone()
            },
            Parts {
                hooks: vec![PartId {
                    kind: ApprovalKind::Hook,
                    source: crate::executable::PartSource::PluginHook,
                    id: "hooks/hooks.json:session_start:0:0".into(),
                }],
                ..agents.clone()
            },
            Parts {
                mcp: vec![PartId {
                    kind: ApprovalKind::Mcp,
                    source: crate::executable::PartSource::Mcp,
                    id: "fixture-server".into(),
                }],
                ..agents.clone()
            },
        ] {
            assert!(loadable(Agent::Codex, tree, &with_other_parts));
        }
        for file in [
            ".agents/extra",
            ".agents/plugins/extra",
            "bin/tool",
            "LICENSE-other/file",
            "monitors.json",
            ".lsp.json",
        ] {
            let path = tree.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
            assert!(loadable(Agent::Codex, tree, &agents), "{file}");
            fs::remove_file(&path).unwrap();
            if let Some("bin" | "LICENSE-other") =
                path.parent().unwrap().file_name().unwrap().to_str()
            {
                fs::remove_dir(path.parent().unwrap()).unwrap();
            }
        }
    }
}
