//! Warnings a sync prints after it changes an agent, worded for people.

use std::collections::BTreeSet;

use crate::{
    agents::{Agent, Desired, DesiredPackage, marker::OwnedPackage},
    lock::Lock,
    output::diagnostic::Diagnostic,
};

/// Ask for one restart of one agent. The `previous version` cause appears only when a
/// hook or MCP server that was already installed changed or went away for this agent.
pub(super) fn restart(agent: Agent, executable_replaced: bool) -> Diagnostic {
    let warning = Diagnostic::warning(format!(
        "restart {} to load the changes",
        agent.display_name()
    ));
    if executable_replaced {
        warning
            .cause("the previous version of a hook or MCP server may run once more")
            .help("two restarts may be needed to load the new version")
    } else {
        warning
    }
}

/// Whether a package that already had hooks or MCP servers was changed or removed.
/// A first install of a hook has no previous version, so it does not count.
pub(super) fn executable_replaced(before: &[OwnedPackage], after: &[OwnedPackage]) -> bool {
    before.iter().any(|old| {
        old.has_executable_parts
            && after
                .iter()
                .find(|new| new.name == old.name)
                .is_none_or(|new| new.fingerprint != old.fingerprint)
    })
}

/// Codex starts MCP servers only from plugins enabled in the user config, and a project
/// install enables the plugin in the project. Say so once, when the package is installed
/// or updated, with the command that gives the user the server in Codex.
pub(super) fn codex_project_mcp(
    agent: Agent,
    project_scope: bool,
    desired: &Desired,
    installed: &BTreeSet<String>,
    lock: &Lock,
) -> Vec<Diagnostic> {
    if agent != Agent::Codex || !project_scope {
        return Vec::new();
    }
    codex_project_mcp_notices(&desired.packages, installed, lock)
}

/// Describe the Codex MCP gap for selected project packages with available Preview parts.
/// Use [`super::desired::prepare_available`] when `ks cache clean` may have removed trees.
pub(crate) fn codex_project_mcp_notices(
    prepared: &[DesiredPackage],
    names: &BTreeSet<String>,
    lock: &Lock,
) -> Vec<Diagnostic> {
    let mut warnings = Vec::new();
    for package in prepared {
        if package.parts.mcp.is_empty() || !names.contains(&package.name) {
            continue;
        }
        let servers: Vec<_> = package
            .parts
            .mcp
            .iter()
            .map(|part| part.id.as_str())
            .collect();
        let locked = lock
            .packages
            .iter()
            .find(|locked| locked.name == package.name);
        let name = &package.name;
        let help = match locked {
            Some(locked)
                if locked
                    .via
                    .as_deref()
                    .is_some_and(|via| via.starts_with("registry:")) =>
            {
                let via = locked.via.as_deref().unwrap_or_default();
                format!(
                    "run `ks add -g {} --agent codex` to use it in Codex",
                    via.strip_prefix("registry:").unwrap_or(via)
                )
            }
            Some(locked) if locked.source.as_str().starts_with("git+") => format!(
                "run `ks add -g {name} --agent codex --git {}` to use it in Codex",
                locked.source.as_str().trim_start_matches("git+")
            ),
            _ => format!(
                "run `ks add -g {name} --agent codex` with the same source to use it in Codex"
            ),
        };
        warnings.push(
            Diagnostic::warning("Codex does not start MCP servers from project plugins")
                .cause(format!(
                    "{} from {name} will not run in Codex",
                    servers.join(", ")
                ))
                .help(help),
        );
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agents::{PackageKind, PartId, Parts, ScopeId},
        checksum::{Domain, Entry, EntryKind, checksum},
        lock::{ApprovalKind, LockedPackage},
        source::SourceId,
        store::{Limits, NamePolicy, Store},
        sync::desired as inputs,
    };

    fn desired(name: &str, tree: &str, executable: bool) -> DesiredPackage {
        DesiredPackage {
            name: name.into(),
            version: Some("1.0.0".parse().unwrap()),
            source: SourceId::parse_git("https://example.test/team/demo", None).unwrap(),
            checksum: format!("sha256:{}", tree.repeat(64)).parse().unwrap(),
            tree: "tree".into(),
            without: Vec::new(),
            kind: PackageKind::Plugin,
            parts: Parts {
                mcp: if executable {
                    vec![PartId {
                        kind: ApprovalKind::Mcp,
                        id: "demo-mcp".into(),
                    }]
                } else {
                    Vec::new()
                },
                ..Parts::default()
            },
            approvals: Vec::new(),
        }
    }

    fn owned(name: &str, tree: &str, executable: bool) -> OwnedPackage {
        OwnedPackage::from_desired(
            &ScopeId::global(),
            &desired(name, tree, executable),
            "0.1.0",
        )
        .unwrap()
    }

    #[test]
    fn a_restart_names_the_agent_and_explains_a_replaced_executable_only_when_it_was() {
        let plain = restart(Agent::Claude, false);
        assert_eq!(plain.headline, "restart Claude Code to load the changes");
        assert!(plain.causes.is_empty() && plain.help.is_empty());
        let replaced = restart(Agent::Codex, true);
        assert_eq!(replaced.headline, "restart Codex to load the changes");
        assert_eq!(
            replaced.causes,
            ["the previous version of a hook or MCP server may run once more"]
        );
        assert_eq!(
            replaced.help,
            ["two restarts may be needed to load the new version"]
        );
    }

    #[test]
    fn only_a_changed_or_removed_hook_package_counts_as_replaced() {
        let hooky = vec![owned("hooky", "1", true)];
        let plain = vec![owned("plain", "2", false)];
        let both = [hooky.clone(), plain.clone()].concat();
        assert!(!executable_replaced(&[], &hooky));
        assert!(!executable_replaced(&both, &hooky));
        assert!(!executable_replaced(&hooky, &both));
        assert!(executable_replaced(&hooky, &[]));
        assert!(executable_replaced(&hooky, &[owned("hooky", "3", true)]));
    }

    fn lock_for(name: &str, via: Option<&str>) -> Lock {
        let source = SourceId::parse_git("https://example.test/team/demo", None).unwrap();
        Lock::new(vec![LockedPackage {
            name: name.into(),
            version: Some("1.0.0".parse().unwrap()),
            source,
            via: via.map(Into::into),
            commit: None,
            checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
            dependencies: Vec::new(),
            without: Vec::new(),
            agents: Vec::new(),
            approvals: Vec::new(),
            agent_trust: Default::default(),
        }])
    }

    #[test]
    fn project_mcp_builder_only_warns_for_selected_prepared_packages() {
        let prepared = [
            desired("selected", "1", true),
            desired("unselected", "2", true),
        ];
        let names = ["selected".into(), "absent".into()].into();
        let lock = Lock::new(
            ["selected", "unselected", "absent"]
                .into_iter()
                .flat_map(|name| lock_for(name, None).packages)
                .collect(),
        );
        let warnings = codex_project_mcp_notices(&prepared, &names, &lock);
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0].causes,
            ["demo-mcp from selected will not run in Codex"]
        );
    }

    #[test]
    fn missing_store_trees_do_not_hide_other_project_mcp_notices() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let packages = ["kept", "cleaned"].map(|name| {
            let mut package = lock_for(name, None).packages.remove(0);
            let entries = [Entry {
                path: ".mcp.json".into(),
                kind: EntryKind::File,
                bytes: format!(r#"{{"mcpServers":{{"{name}-mcp":{{"command":"fixture"}}}}}}"#)
                    .into_bytes(),
            }];
            package.checksum = checksum(Domain::Tree, &entries).unwrap();
            store
                .add_tree(
                    &entries,
                    &package.checksum,
                    NamePolicy::Host,
                    Limits::default(),
                )
                .unwrap();
            package
        });
        std::fs::remove_dir_all(store.tree_path(&packages[1].checksum)).unwrap();
        let lock = Lock::new(packages.into());
        let prepared = inputs::prepare_available(&lock, &store).unwrap();
        let names = ["kept".into(), "cleaned".into()].into();
        let warnings = codex_project_mcp_notices(&prepared, &names, &lock);
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0].causes,
            ["kept-mcp from kept will not run in Codex"]
        );
    }

    #[test]
    fn a_project_install_of_an_mcp_server_warns_once_in_words_for_codex_only() {
        let wanted = Desired::new(vec![
            desired("hooky", "1", true),
            desired("plain", "2", false),
        ])
        .unwrap();
        let installed: BTreeSet<_> = ["hooky".to_owned(), "plain".to_owned()].into();
        let lock = lock_for("hooky", None);
        let warnings = codex_project_mcp(Agent::Codex, true, &wanted, &installed, &lock);
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0].headline,
            "Codex does not start MCP servers from project plugins"
        );
        assert_eq!(
            warnings[0].causes,
            ["demo-mcp from hooky will not run in Codex"]
        );
        assert_eq!(
            warnings[0].help,
            [
                "run `ks add -g hooky --agent codex --git https://example.test/team/demo` to use it in Codex"
            ]
        );
        let registry = lock_for("hooky", Some("registry:team/hooky"));
        assert_eq!(
            codex_project_mcp(Agent::Codex, true, &wanted, &installed, &registry)[0].help,
            ["run `ks add -g team/hooky --agent codex` to use it in Codex"]
        );
        // Not for Claude, not for global scope, and not for a package this run left alone.
        assert!(codex_project_mcp(Agent::Claude, true, &wanted, &installed, &lock).is_empty());
        assert!(codex_project_mcp(Agent::Codex, false, &wanted, &installed, &lock).is_empty());
        assert!(codex_project_mcp(Agent::Codex, true, &wanted, &BTreeSet::new(), &lock).is_empty());
    }
}
