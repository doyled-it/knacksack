//! Warnings a sync prints after it changes an agent, worded for people.

use std::{collections::BTreeSet, path::Path};

use crate::{
    agents::{Agent, Desired, DesiredPackage, marker::OwnedPackage},
    git::Git,
    lock::Lock,
    marketplace::folder,
    output::{diagnostic::Diagnostic, sanitize},
    source::SourceId,
};

pub(super) fn ignored_marketplace_files(
    git: &Git,
    base: &Path,
    lock: &Lock,
    installing: &BTreeSet<String>,
    verbose: bool,
) -> Vec<Diagnostic> {
    let mut notices = Vec::new();
    let mut checked = BTreeSet::new();
    for record in &lock.path_marketplaces {
        let Ok(identity) = SourceId::marketplace_path(&record.path) else {
            continue;
        };
        let subdirs: Vec<_> = lock
            .packages
            .iter()
            .filter(|package| {
                package.via.as_deref() == Some(identity.as_str())
                    && installing.contains(&package.name)
            })
            .filter_map(|package| folder::plugin_subdir(&identity, &package.source))
            .collect();
        if subdirs.is_empty() || !checked.insert(identity) {
            continue;
        }
        let Ok(directory) = folder::directory(base, &record.path) else {
            continue;
        };
        if !directory
            .ancestors()
            .any(|parent| parent.join(".git").symlink_metadata().is_ok())
        {
            continue;
        }
        let output = git
            .ignored_files(&directory, &subdirs)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                String::from_utf8(bytes).map_err(|error| error.utf8_error().to_string())
            });
        let output = match output {
            Ok(output) => output,
            Err(reason) => {
                notices.push(
                    Diagnostic::warning(format!(
                        "could not count Git-ignored files in marketplace `{}`",
                        sanitize::text(&record.path)
                    ))
                    .cause(sanitize::text(&reason).into_owned()),
                );
                continue;
            }
        };
        let files: BTreeSet<_> = output
            .split_terminator('\0')
            .filter(|file| {
                subdirs.iter().any(|subdir| {
                    let relative = if *subdir == "." {
                        Some(*file)
                    } else {
                        file.strip_prefix(subdir)
                            .and_then(|rest| rest.strip_prefix('/'))
                    };
                    relative.is_some_and(|relative| {
                        relative != "ks.lock" && !relative.split('/').any(|part| part == ".git")
                    })
                })
            })
            .collect();
        let count = files.len();
        if count > 0 {
            let noun = if count == 1 { "file" } else { "files" };
            let mut warning = Diagnostic::warning(format!(
                "{count} Git-ignored {noun} will be installed from marketplace `{}`",
                sanitize::text(&record.path)
            ));
            if verbose {
                warning.causes.extend(
                    files
                        .into_iter()
                        .take(20)
                        .map(|file| sanitize::text(file).into_owned()),
                );
            }
            notices.push(warning);
        }
    }
    notices
}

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

/// Whether an installed hook or MCP server of this agent had its definition or code
/// changed, or was removed. The part digests in the two locks decide, so a skills-only
/// update leaves the previous hook where it was. A first install has no previous version,
/// and a changed powers declaration does not replace the program.
pub(super) fn executable_replaced(
    previous: &Lock,
    current: &Lock,
    before: &[OwnedPackage],
) -> bool {
    before
        .iter()
        .filter(|owned| owned.has_executable_parts)
        .any(|owned| {
            let Some(old) = previous
                .packages
                .iter()
                .find(|package| package.name == owned.name)
            else {
                return false;
            };
            let new = current
                .packages
                .iter()
                .find(|package| package.name == owned.name);
            old.approvals.iter().any(|approval| {
                !new.is_some_and(|new| {
                    new.approvals.iter().any(|kept| {
                        kept.kind == approval.kind
                            && kept.id == approval.id
                            && kept.digest == approval.digest
                    })
                })
            })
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
        lock::{Approval, ApprovalKind, LockedPackage},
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

    fn locked_parts(name: &str, parts: &[(ApprovalKind, &str, char, char)]) -> Lock {
        let mut package = lock_for(name, None).packages.remove(0);
        package.approvals = parts
            .iter()
            .map(|(kind, id, digest, powers)| Approval {
                kind: *kind,
                id: (*id).into(),
                digest: format!("sha256:{}", digest.to_string().repeat(64))
                    .parse()
                    .unwrap(),
                powers: format!("sha256:{}", powers.to_string().repeat(64))
                    .parse()
                    .unwrap(),
            })
            .collect();
        Lock::new(vec![package])
    }

    #[test]
    fn only_a_changed_or_removed_hook_or_server_counts_as_replaced() {
        use ApprovalKind::{Hook, Mcp};
        let hooky = vec![owned("hooky", "1", true)];
        let plain = vec![owned("plain", "2", false)];
        let both = [hooky.clone(), plain.clone()].concat();
        let hook = ("hooks/hooks.json:session_start:0:0", 'a');
        let before = locked_parts(
            "hooky",
            &[(Hook, hook.0, hook.1, 'e'), (Mcp, "demo-mcp", 'b', 'e')],
        );
        // A first install, a package without parts and a package that gains parts replace nothing.
        assert!(!executable_replaced(&Lock::new(Vec::new()), &before, &[]));
        assert!(!executable_replaced(&before, &before, &both[1..]));
        // The tree changed (new owned fingerprint) but every part digest is the same.
        let skills_only = vec![owned("hooky", "3", true)];
        assert!(!executable_replaced(&before, &before, &hooky));
        assert!(!executable_replaced(&before, &before, &skills_only));
        // A changed declaration does not replace the program.
        let powers = locked_parts(
            "hooky",
            &[(Hook, hook.0, hook.1, 'f'), (Mcp, "demo-mcp", 'b', 'e')],
        );
        assert!(!executable_replaced(&before, &powers, &hooky));
        // A changed definition or code, a removed part and a removed package do.
        let edited = locked_parts(
            "hooky",
            &[(Hook, hook.0, 'c', 'e'), (Mcp, "demo-mcp", 'b', 'e')],
        );
        assert!(executable_replaced(&before, &edited, &hooky));
        let dropped = locked_parts("hooky", &[(Mcp, "demo-mcp", 'b', 'e')]);
        assert!(executable_replaced(&before, &dropped, &hooky));
        assert!(executable_replaced(&before, &Lock::new(Vec::new()), &hooky));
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
