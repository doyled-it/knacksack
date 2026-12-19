//! Review executable parts and resume explicitly accepted Codex grants.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    ExitCode,
    agents::{
        Adapter, AdapterError, Agent, AgentEnv, ApprovedTrust, Desired, DesiredPackage, ScopeId,
        build, codex::supports_hook_command, local_trust::LocalTrust, marker::Owned,
        state::atomic_write,
    },
    checksum::Checksum,
    executable::PartSource,
    lock::{Approval, ApprovalKind, Lock},
    marketplace::folder,
    output::{
        diagnostic::Diagnostic,
        powers::{POWERS_CHANGED, write_review},
        sync::{part_label, review_field},
        theme::Theme,
    },
    source::SourceId,
    store::Store,
};
use knacksack_index::powers::PowerTable;

use super::{desired, diff, edit::Operation, engine, engine::Report, session::Session};

/// The reason an executable part needs confirmation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    /// A matching lock approval is absent.
    New,
    /// This machine has yet to confirm the lock approval.
    Local,
    /// The exact Codex hook and store checksum need confirmation.
    Codex,
    /// An otherwise approved part belongs to a package this agent does not own in this scope.
    /// Local and Codex reasons take precedence when they apply to the same part.
    NewTarget,
}

impl Case {
    /// Wording shown in an installation prompt.
    pub fn description(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Local => "the lock approves this; confirm it on this machine",
            Self::Codex => "this hook needs a Codex trust grant",
            Self::NewTarget => "installing the package for this agent needs approval in this scope",
        }
    }
}

/// What the previous lock said about a part that now needs a lock approval.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum History {
    /// The previous lock had no approval for this part.
    New,
    /// The previous lock approved this part with other content or powers.
    Changed {
        approved: String,
        reason: ChangeReason,
        /// Whether the declared powers changed, including when the content also changed.
        powers_changed: bool,
    },
    /// The previous lock approved this exact part.
    Unchanged { approved: String },
}

/// The difference between a part and its earlier approval.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeReason {
    /// The earlier part digest cannot be verified from the available trees.
    Changed,
    /// The part or its extra loader fields changed.
    DefinitionChanged,
    /// The package's shared code changed.
    CodeChanged,
    /// The definition and shared code both changed.
    CodeAndDefinitionChanged,
    /// The same tree was approved with a different digest format.
    OlderDigestFormat,
    /// The publisher changed this part's declared powers.
    PowersChanged,
}

impl ChangeReason {
    pub(super) fn description(self, approved: &str, powers_changed: bool) -> String {
        let change = match self {
            Self::Changed => "changed",
            Self::DefinitionChanged => "the definition changed",
            Self::CodeChanged => "code shipped with this package changed",
            Self::CodeAndDefinitionChanged => {
                "code shipped with this package and the part's definition changed"
            }
            Self::OlderDigestFormat => "approved under an older digest format",
            Self::PowersChanged => POWERS_CHANGED,
        };
        let change = if powers_changed && self != Self::PowersChanged {
            format!("{change}, and {POWERS_CHANGED}")
        } else {
            change.into()
        };
        if self == Self::OlderDigestFormat {
            change
        } else {
            format!("{change} since you approved {}", review_field(approved))
        }
    }
}

/// An executable part shown to the user before any installation.
#[derive(Debug, Serialize)]
pub struct Needed {
    pub(crate) package: String,
    version: Option<String>,
    #[serde(skip)]
    folder: Option<(PathBuf, String)>,
    agents: Vec<&'static str>,
    kind: &'static str,
    id: String,
    event: Option<String>,
    command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    review_detail: Option<String>,
    powers_declared: bool,
    pub(crate) case: Case,
    earlier_checksum_confirmed: bool,
    history: History,
    #[serde(skip)]
    part_kind: ApprovalKind,
    #[serde(skip)]
    definition: Option<(PartSource, String)>,
    #[serde(skip)]
    selector: Option<String>,
    #[serde(skip)]
    powers: PowerTable,
    #[serde(skip)]
    approval: Approval,
    #[serde(skip)]
    grant: Option<GrantEvidence>,
    #[serde(skip)]
    pub(super) recovering_grant: bool,
    #[serde(skip)]
    skip_scope: SkipScope,
    #[serde(skip)]
    covered_by: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
struct SkipScope {
    hooks: usize,
    already_approved: usize,
    has_loose_hooks: bool,
}

impl Needed {
    pub(super) fn matches_approval(&self, package: &str, approval: &Approval) -> bool {
        self.package == package && self.approval == *approval
    }

    pub(super) fn unreviewed_agent(&self, reviewed: &[Self]) -> Option<&'static str> {
        self.agents
            .iter()
            .copied()
            .find(|agent| {
                !reviewed.iter().any(|part| {
                    part.matches_approval(&self.package, &self.approval)
                        && part.agents.contains(agent)
                })
            })
            .map(agent_label)
    }

    pub(crate) fn key(&self) -> PartKey {
        PartKey {
            package: self.package.clone(),
            selector: self.selector.clone().unwrap_or_default(),
        }
    }

    /// A part for renderer tests.
    #[cfg(test)]
    pub(crate) fn fixture(
        package: &str,
        version: Option<&str>,
        agents: &[&'static str],
        kind: ApprovalKind,
        id: &str,
        command: &str,
        case: Case,
    ) -> Self {
        let digest: Checksum = format!("sha256:{}", "1".repeat(64)).parse().unwrap();
        Self {
            package: package.into(),
            version: version.map(Into::into),
            folder: None,
            agents: agents.to_vec(),
            kind: kind.as_str(),
            id: id.into(),
            event: None,
            command: command.into(),
            review_detail: None,
            powers_declared: false,
            case,
            earlier_checksum_confirmed: false,
            history: History::New,
            part_kind: kind,
            definition: None,
            selector: if kind == ApprovalKind::Hook {
                crate::lock::hook_event(id).map(|event| format!("hook:{event}"))
            } else {
                Some(format!("{}:{id}", kind.as_str()))
            },
            powers: PowerTable::default(),
            approval: Approval {
                kind,
                id: id.into(),
                digest: digest.clone(),
                powers: digest,
            },
            grant: None,
            recovering_grant: false,
            skip_scope: SkipScope::default(),
            covered_by: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn with_powers(mut self, powers: PowerTable) -> Self {
        self.powers_declared = true;
        self.powers = powers;
        self
    }
}

impl Needed {
    fn label(&self, verbose: bool) -> String {
        review_field(&part_label(
            self.part_kind,
            &self.id,
            self.definition
                .as_ref()
                .map(|(source, path)| (*source, path.as_str())),
            verbose,
        ))
    }

    /// What the part does, in words: runs a command, connects to a URL or loads code.
    fn action(&self) -> String {
        if let Some(detail) = &self.review_detail {
            return detail.clone();
        }
        if self.part_kind == ApprovalKind::Module {
            return review_field(&self.command);
        }
        if let Some(handler) = self.command.strip_prefix("hook type not a command: ") {
            return format!("is a `{}` hook that ks cannot show", review_field(handler));
        }
        let command = review_field(&self.command);
        if self.command.is_empty() || self.command == "command or URL not declared" {
            "does not declare its command".into()
        } else if self.part_kind == ApprovalKind::Mcp
            && (self.command.starts_with("https://") || self.command.starts_with("http://"))
        {
            format!("connects to `{command}`")
        } else {
            format!("runs `{command}`")
        }
    }

    fn cannot_skip(&self) -> bool {
        self.part_kind == ApprovalKind::Hook && self.selector.is_none()
    }

    /// Why the part asks, in words.
    fn reason(&self) -> String {
        if self.earlier_checksum_confirmed {
            return "content changed since you confirmed it".into();
        }
        match (&self.case, &self.history) {
            (
                Case::New,
                History::Changed {
                    approved,
                    reason,
                    powers_changed,
                },
            ) => reason.description(approved, *powers_changed),
            (Case::New, History::Unchanged { .. }) => Case::Local.description().into(),
            (case, _) => case.description().into(),
        }
    }

    /// One line for the part: its name, what it does and why it asks.
    pub fn description(&self) -> String {
        format!("{} {}: {}", self.label(false), self.action(), self.reason())
    }

    pub(super) fn set_history(&mut self, history: History) {
        self.history = history;
    }
}

/// The review shown before anything is installed: one header per package, then each part
/// on a short line, the reason it asks, and what the publisher declared it may do.
/// Raw part ids appear only with `verbose`.
pub(crate) fn write_review_lines(
    out: &mut impl Write,
    theme: &Theme,
    needed: &[Needed],
    verbose: bool,
) -> io::Result<()> {
    let mut shown: Vec<(&str, &[&'static str])> = Vec::new();
    for part in needed {
        let header = (part.package.as_str(), part.agents.as_slice());
        if shown.contains(&header) {
            continue;
        }
        let first_package = !shown.iter().any(|(name, _)| *name == header.0);
        shown.push(header);
        write_header(out, part, part.agents.iter().copied(), first_package)?;
        for part in needed
            .iter()
            .filter(|other| (other.package.as_str(), other.agents.as_slice()) == header)
        {
            write_part(out, theme, part, verbose, "  ", "", 0)?;
        }
    }
    Ok(())
}

fn write_header<'a>(
    out: &mut impl Write,
    part: &Needed,
    agents: impl Iterator<Item = &'a str>,
    show_folder: bool,
) -> io::Result<()> {
    let names: BTreeSet<_> = agents.map(agent_label).collect();
    let version = part
        .version
        .as_deref()
        .map_or_else(|| "(untagged)".to_owned(), review_field);
    writeln!(
        out,
        "{} {version}, for {}:",
        review_field(&part.package),
        names.into_iter().collect::<Vec<_>>().join(" and ")
    )?;
    if show_folder && let Some((resolved, declared)) = &part.folder {
        writeln!(
            out,
            "  from the folder {} (declared as {})",
            crate::output::sanitize::entry(&resolved.to_string_lossy()),
            review_field(declared)
        )?;
    }
    Ok(())
}

fn agent_label(name: &str) -> &str {
    match name {
        "claude" => Agent::Claude.display_name(),
        "codex" => Agent::Codex.display_name(),
        other => other,
    }
}

fn write_part(
    out: &mut impl Write,
    theme: &Theme,
    part: &Needed,
    verbose: bool,
    indent: &str,
    number: &str,
    header_agent_count: usize,
) -> io::Result<()> {
    let agent = if part.agents.len() < header_agent_count {
        format!(
            " (for {})",
            part.agents
                .iter()
                .map(|name| agent_label(name))
                .collect::<Vec<_>>()
                .join(" and ")
        )
    } else {
        String::new()
    };
    write!(
        out,
        "{indent}{number}{} {}{agent}",
        part.label(verbose),
        part.action()
    )?;
    if part.cannot_skip() {
        write!(out, " (cannot be skipped on its own")?;
        if let Some(container) = part.covered_by.as_deref().and_then(container_name) {
            write!(out, "; skipping {container} also leaves it out")?;
        }
        write!(out, ")")?;
    }
    writeln!(out)?;
    let details = format!("{indent}  ");
    writeln!(out, "{details}{}", part.reason())?;
    write_review(
        out,
        theme,
        &details,
        part.powers_declared.then_some(&part.powers),
        verbose,
    )
}

fn container_name(selector: &str) -> Option<String> {
    let (folder, name) = selector.split_once('/')?;
    let kind = match folder {
        "skills" => "skill",
        "commands" => "command",
        "agents" => "agent",
        _ => return None,
    };
    Some(format!("{kind} {}", review_field(name)))
}

pub(crate) fn hooks_or_mcp_only(needed: &[Needed]) -> bool {
    needed
        .iter()
        .all(|part| matches!(part.part_kind, ApprovalKind::Hook | ApprovalKind::Mcp))
}

pub(crate) fn write_prompt_lines(
    out: &mut impl Write,
    theme: &Theme,
    needed: &[Needed],
    skippable: &[PartKey],
    verbose: bool,
) -> io::Result<()> {
    if skippable.is_empty() {
        return write_review_lines(out, theme, needed, verbose);
    }
    let mut packages = BTreeMap::<_, Vec<_>>::new();
    for part in needed {
        packages.entry(&part.package).or_default().push(part);
    }
    for (package, parts) in packages {
        let agents: BTreeSet<_> = parts
            .iter()
            .flat_map(|part| part.agents.iter().copied())
            .collect();
        write_header(out, parts[0], agents.iter().copied(), true)?;
        for (index, key) in skippable
            .iter()
            .enumerate()
            .filter(|(_, key)| key.package == *package)
        {
            let mut members: Vec<_> = parts
                .iter()
                .copied()
                .filter(|part| {
                    part.selector.as_ref() == Some(&key.selector)
                        || part.covered_by.as_ref() == Some(&key.selector)
                })
                .collect();
            members.sort_by_key(|part| part.covered_by.is_some());
            let scope = members
                .iter()
                .find(|part| part.selector.as_ref() == Some(&key.selector))
                .expect("a skip option has a reviewed part")
                .skip_scope;
            let container = container_name(&key.selector);
            if let [part] = members.as_slice()
                && scope.hooks <= members.len()
            {
                let number = format!("{}. ", index + 1);
                write_part(out, theme, part, verbose, "  ", &number, agents.len())?;
                if let Some(container) = &container {
                    writeln!(out, "    skipping this hook leaves out {container}")?;
                }
            } else if let Some(container) = &container {
                writeln!(
                    out,
                    "  {}. {container} ({} hooks)",
                    index + 1,
                    members.len()
                )?;
                write!(out, "    skipping this leaves out the whole {container}")?;
                if scope.has_loose_hooks {
                    write!(out, ", including hooks in other files in its folder")?;
                }
                writeln!(out)?;
                if scope.already_approved > 0 {
                    let noun = if scope.already_approved == 1 {
                        "hook"
                    } else {
                        "hooks"
                    };
                    writeln!(
                        out,
                        "    also removes {} {noun} you already approved",
                        scope.already_approved
                    )?;
                }
                for part in members {
                    write_part(out, theme, part, verbose, "    ", "", agents.len())?;
                }
            } else {
                let event =
                    review_field(key.selector.strip_prefix("hook:").unwrap_or(&key.selector));
                if scope.hooks > members.len() {
                    writeln!(out, "  {}. hook: {event} (every {event} hook)", index + 1)?;
                    if scope.already_approved > 0 {
                        let noun = if scope.already_approved == 1 {
                            "hook"
                        } else {
                            "hooks"
                        };
                        writeln!(
                            out,
                            "    also removes {} {noun} you already approved",
                            scope.already_approved
                        )?;
                    }
                } else {
                    writeln!(
                        out,
                        "  {}. hook: {event} ({} hooks)",
                        index + 1,
                        members.len()
                    )?;
                }
                for part in members {
                    write_part(out, theme, part, verbose, "    ", "", agents.len())?;
                }
            }
        }
        for part in parts
            .into_iter()
            .filter(|part| part.covered_by.is_none() && !skippable.contains(&part.key()))
        {
            write_part(out, theme, part, verbose, "  ", "", agents.len())?;
        }
    }
    Ok(())
}

/// Name the parts for the error shown when no prompt can run:
/// `hooky's hook and MCP server need confirmation on this machine`.
fn blocked_headline(needed: &[Needed]) -> String {
    let mut packages: Vec<&str> = Vec::new();
    for part in needed {
        if !packages.contains(&part.package.as_str()) {
            packages.push(&part.package);
        }
    }
    let phrases: Vec<String> = packages
        .iter()
        .map(|package| {
            let count = |kind| {
                needed
                    .iter()
                    .filter(|part| part.package == *package && part.part_kind == kind)
                    .count()
            };
            let mut kinds = Vec::new();
            for (kind, one, many) in [
                (ApprovalKind::Hook, "hook", "hooks"),
                (ApprovalKind::Mcp, "MCP server", "MCP servers"),
                (ApprovalKind::Lsp, "language server", "language servers"),
                (ApprovalKind::Monitor, "monitor", "monitors"),
                (ApprovalKind::Module, "module", "modules"),
                (ApprovalKind::Setting, "status line", "status lines"),
            ] {
                match count(kind) {
                    0 => {}
                    1 => kinds.push(one.to_owned()),
                    more => kinds.push(format!("{more} {many}")),
                }
            }
            format!("{}'s {}", review_field(package), kinds.join(" and "))
        })
        .collect();
    let subject = match phrases.as_slice() {
        [] => "executable parts".to_owned(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let plural = needed.len() > 1;
    format!(
        "{subject} {} confirmation on this machine",
        if plural { "need" } else { "needs" }
    )
}

/// The outcome of asking for one confirmation for the whole run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer {
    /// The user accepted the listed parts.
    Accepted,
    /// The user accepted the review with these groups excluded.
    Skip(Vec<PartKey>),
    /// The user declined or closed the prompt.
    Declined,
    /// This invocation cannot display a prompt.
    Unavailable,
}

/// One persisted exclusion for a direct dependency.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PartKey {
    pub(crate) package: String,
    pub(crate) selector: String,
}

/// A terminal or test implementation of the single confirmation.
pub trait Prompter {
    /// Ask once for the given executable parts.
    fn confirm(&self, needed: &[Needed], skippable: &[PartKey]) -> Answer;
}

#[derive(Clone, Copy)]
pub(super) struct ReviewState<'a> {
    pub lock: &'a Lock,
    pub owned: &'a Owned,
    pub missing_grants: &'a BTreeSet<(String, Checksum)>,
}

pub(super) fn reviewable_missing_grants(
    adapter: &dyn Adapter,
    env: &AgentEnv,
    scope: &ScopeId,
    owned: &Owned,
    include_revoked: bool,
) -> Result<BTreeSet<(String, Checksum)>, AdapterError> {
    match (adapter.hook_trust(), owned.as_ref()) {
        (Some(hooks), Some(owner)) => hooks.missing_grants(env, scope, owner, include_revoked),
        _ => Ok(BTreeSet::new()),
    }
}

fn needs_installation_review(owned: &Owned, name: &str, source: &SourceId) -> bool {
    owned.as_ref().is_none_or(|owner| {
        !owner
            .packages
            .iter()
            .any(|package| package.name == name && &package.source == source)
    })
}

/// Preview executable reviews for new targets and missing grants before adoption.
pub(crate) fn preview_new_targets(
    session: &Session,
    env: &AgentEnv,
    store: &Store,
    adapters: &[&dyn Adapter],
    previous: Option<&Lock>,
    proposed: Option<&Lock>,
    explicit_trust: bool,
) -> Result<Vec<Needed>, Diagnostic> {
    let Some(lock) = proposed.or(previous) else {
        return Ok(Vec::new());
    };
    let local = LocalTrust::open(&env.state_dir)?;
    let evidence = Evidence::read(&session.grant_evidence_path(), &session.scope)?;
    let mut needed = Vec::new();
    for &adapter in adapters {
        let agent = adapter.agent();
        if !engine::present(env, &session.scope, agent) {
            continue;
        }
        let owned = adapter.owned(env, &session.scope)?;
        let missing_grants =
            reviewable_missing_grants(adapter, env, &session.scope, &owned, explicit_trust)?;
        let packages = lock
            .packages
            .iter()
            .filter(|package| {
                desired::targets(package, agent)
                    && ((proposed.is_some()
                        && needs_installation_review(&owned, &package.name, &package.source))
                        || session.scope.plugin_key(&package.name).is_ok_and(|key| {
                            missing_grants.iter().any(|(hook, checksum)| {
                                &package.checksum == checksum
                                    && hook
                                        .split_once(':')
                                        .is_some_and(|(plugin, _)| plugin == key)
                            })
                        }))
            })
            .map(|package| desired::package(package, store, &desired::Mode::Preview))
            .collect::<Result<Vec<_>, _>>()?;
        let mut wanted = Desired::new(
            packages
                .into_iter()
                .filter(|package| desired::skip_reason(agent, package).is_none())
                .collect(),
        )?;
        prepare(
            &session.scope,
            &mut wanted,
            agent,
            ReviewState {
                lock,
                owned: &owned,
                missing_grants: &missing_grants,
            },
            &local,
            &evidence,
            &mut needed,
        )?;
    }
    describe_folders(&mut needed, lock, session.manifest_dir())?;
    if let Some(previous) = previous {
        describe_history(
            &mut needed,
            previous,
            lock,
            &mut diff::Trees::new(store, store),
        );
    }
    Ok(needed)
}

pub(super) fn prepare(
    scope: &ScopeId,
    wanted: &mut Desired,
    agent: Agent,
    state: ReviewState<'_>,
    local: &LocalTrust,
    evidence: &Evidence,
    needed: &mut Vec<Needed>,
) -> Result<(), Diagnostic> {
    for package in &mut wanted.packages {
        let approvals = desired::computed_approvals(
            &package.name,
            &package.checksum,
            &package.parts,
            &package.tree,
        )?;
        if approvals.is_empty() {
            continue;
        }
        let new_target = needs_installation_review(state.owned, &package.name, &package.source);
        let commands = build::commands_after_without(&package.tree, &package.without)?;
        for (approval, declaration) in approvals {
            let Some(part) = package
                .parts
                .for_agent(agent)
                .find(|part| part.kind == approval.kind && part.id == approval.id)
            else {
                continue;
            };
            let powers_declared = declaration.is_some();
            let present = state.lock.is_approved(
                &package.name,
                &package.source,
                approval.kind,
                &approval.id,
                &approval.digest,
                &approval.powers,
            );
            let source = commands.iter().find(|command| {
                command.part.kind == approval.kind && command.part.id == approval.id
            });
            let command = source.map_or("command or URL not declared", |source| {
                source.command.as_str()
            });
            let grant = if agent == Agent::Codex && source.is_some_and(supports_hook_command) {
                Some(GrantEvidence {
                    scope: scope.key().into(),
                    plugin: scope.plugin_key(&package.name)?,
                    hook: approval.id.clone(),
                    checksum: package.checksum.clone(),
                })
            } else {
                None
            };
            let pending_grant = grant.as_ref().is_some_and(|grant| {
                evidence.entries.contains(grant)
                    && !state
                        .owned
                        .as_ref()
                        .is_some_and(|owner| grant.committed(owner))
            });
            let missing_grant = grant.as_ref().is_some_and(|grant| {
                state.missing_grants.contains(&(
                    format!("{}:{}", grant.plugin, grant.hook),
                    grant.checksum.clone(),
                ))
            });
            let case = if !present {
                Some(Case::New)
            } else if local.local_approval_required(
                &package.name,
                &package.source,
                &approval,
                agent,
                part.source,
            ) {
                Some(Case::Local)
            } else if grant.is_some()
                && !pending_grant
                && (missing_grant
                    || local.hook_confirmation_required(
                        &package.name,
                        &package.source,
                        &approval,
                        &package.checksum,
                    ))
            {
                Some(Case::Codex)
            } else if new_target && !pending_grant {
                Some(Case::NewTarget)
            } else {
                None
            };
            if let Some(case) = case {
                let earlier_checksum_confirmed = case == Case::Codex
                    && local.confirmed_earlier_hook(
                        &package.name,
                        &package.source,
                        &approval,
                        &package.checksum,
                    );
                let command = match source.and_then(|source| source.handler.as_deref()) {
                    Some(handler) if handler != "command" => {
                        format!("hook type not a command: {handler}")
                    }
                    _ => command.into(),
                };
                let entry = Needed {
                    package: package.name.clone(),
                    version: package.version.as_ref().map(ToString::to_string),
                    folder: None,
                    agents: vec![agent.as_str()],
                    kind: approval.kind.as_str(),
                    id: approval.id.clone(),
                    event: source.and_then(|source| source.event.clone()),
                    command,
                    review_detail: source.and_then(|source| source.review_detail.clone()),
                    powers_declared,
                    case,
                    earlier_checksum_confirmed,
                    history: History::New,
                    part_kind: approval.kind,
                    definition: source.map(|command| (part.source, command.path.clone())),
                    selector: part.selector(),
                    powers: declaration.map_or_else(PowerTable::default, |powers| powers.table()),
                    approval: approval.clone(),
                    grant,
                    recovering_grant: missing_grant && case == Case::Codex && !new_target,
                    skip_scope: SkipScope::default(),
                    covered_by: None,
                };
                if let Some(previous) = needed.iter_mut().find(|previous| {
                    previous.package == entry.package && previous.approval == entry.approval
                }) {
                    previous.agents.extend(entry.agents);
                    if entry.grant.is_some() {
                        previous.grant = entry.grant;
                    }
                    previous.recovering_grant &= entry.recovering_grant;
                } else {
                    needed.push(entry);
                }
            }
            package.approvals.push(approval);
        }
    }
    Ok(())
}

pub(super) fn describe_folders(
    needed: &mut [Needed],
    lock: &Lock,
    manifest_dir: &Path,
) -> Result<(), Diagnostic> {
    for package in &lock.packages {
        let Some(record) = folder::locked_record(lock, package) else {
            continue;
        };
        let mut parts = needed
            .iter_mut()
            .filter(|part| part.package == package.name)
            .peekable();
        if parts.peek().is_none() {
            continue;
        }
        let resolved = folder::directory(manifest_dir, &record.path)?;
        #[cfg(windows)]
        let resolved = crate::scope::canonical_path(&resolved);
        for part in parts {
            part.folder = Some((resolved.clone(), record.path.clone()));
        }
    }
    Ok(())
}

/// Describe the full set of hooks a selector would exclude across agents.
pub(super) fn describe_skip_scope(
    needed: &mut [Needed],
    skippable: &[PartKey],
    packages: &[DesiredPackage],
    lock: &Lock,
) {
    for key in skippable {
        if !needed
            .iter()
            .any(|part| part.part_kind == ApprovalKind::Hook && part.key() == *key)
        {
            continue;
        }
        let package = packages
            .iter()
            .find(|package| package.name == key.package)
            .expect("the reviewed package was prepared");
        let locked = lock
            .packages
            .iter()
            .find(|package| package.name == key.package)
            .expect("the reviewed package is in the lock");
        let mut scope = SkipScope::default();
        let container = container_name(&key.selector).is_some();
        for part in &package.parts.hooks {
            if !part.excluded_by(&key.selector) {
                continue;
            }
            scope.hooks += 1;
            let mut review = needed.iter_mut().find(|review| {
                review.package == key.package
                    && review.part_kind == ApprovalKind::Hook
                    && review.id == part.id
            });
            if container && part.selector().is_none() {
                scope.has_loose_hooks = true;
                if let Some(review) = &mut review {
                    review.covered_by = Some(key.selector.clone());
                }
            }
            let shown = review.is_some();
            if !shown
                && locked
                    .approvals
                    .iter()
                    .any(|approval| approval.kind == ApprovalKind::Hook && approval.id == part.id)
            {
                scope.already_approved += 1;
            }
        }
        for part in needed.iter_mut().filter(|part| part.key() == *key) {
            part.skip_scope = scope;
        }
    }
}

/// Tell each part that asks again what the previous lock said about it.
pub(super) fn describe_history(
    needed: &mut [Needed],
    previous: &Lock,
    current: &Lock,
    trees: &mut diff::Trees<'_>,
) {
    for part in needed.iter_mut().filter(|part| part.case == Case::New) {
        let Some(package) = current
            .packages
            .iter()
            .find(|package| package.name == part.package)
        else {
            continue;
        };
        part.set_history(diff::history(
            diff::previous_package(previous, package),
            package,
            &part.approval,
            trees,
        ));
    }
}

pub(super) fn add_lock_approvals(lock: &mut Lock, needed: &[Needed]) {
    for part in needed.iter().filter(|part| part.case == Case::New) {
        if let Some(package) = lock
            .packages
            .iter_mut()
            .find(|package| package.name == part.package)
        {
            package.approvals.retain(|approval| {
                approval.kind != part.approval.kind || approval.id != part.approval.id
            });
            package.approvals.push(part.approval.clone());
        }
    }
}

pub(super) fn apply_skips(
    text: &str,
    direct: &crate::manifest::Manifest,
    lock: &mut Lock,
    prepared: &[DesiredPackage],
    skipped: Vec<PartKey>,
) -> Result<String, Diagnostic> {
    let mut document = crate::manifest::ManifestDoc::parse(text)?;
    let mut by_package = BTreeMap::<_, Vec<_>>::new();
    for key in skipped {
        by_package
            .entry(key.package)
            .or_default()
            .push(key.selector);
    }
    for (name, selectors) in by_package {
        let mut spec = super::edit::spec_of(direct, &name);
        let package = lock
            .packages
            .iter_mut()
            .find(|package| package.name == name)
            .expect("the skipped groups came from the lock");
        let parts = &prepared
            .iter()
            .find(|item| item.name == name)
            .expect("the reviewed package was prepared")
            .parts;
        package.approvals.retain(|approval| {
            !parts.executable().any(|part| {
                part.kind == approval.kind
                    && part.id == approval.id
                    && selectors.iter().any(|selector| part.excluded_by(selector))
            })
        });
        for selector in selectors {
            if !package.without.contains(&selector) {
                package.without.push(selector.clone());
            }
            if !spec.without.contains(&selector) {
                spec.without.push(selector);
            }
        }
        package.without.sort_unstable();
        spec.without.sort_unstable();
        document.add_dependency(&name, &spec)?;
    }
    Ok(document.to_string())
}

pub(super) fn record_local(
    local: &mut LocalTrust,
    lock: &Lock,
    needed: &[Needed],
) -> Result<(), AdapterError> {
    for part in needed {
        let package = lock
            .packages
            .iter()
            .find(|package| package.name == part.package)
            .expect("needed package is locked");
        local.record(&package.name, &package.source, &part.approval)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct GrantEvidence {
    scope: String,
    plugin: String,
    hook: String,
    checksum: Checksum,
}

impl GrantEvidence {
    fn committed(&self, owner: &crate::agents::marker::Owner) -> bool {
        let key = format!("{}:{}", self.plugin, self.hook);
        owner
            .trusted
            .iter()
            .chain(&owner.user_trusted)
            .any(|record| {
                record.plugin_key == self.plugin
                    && record.store_checksum == self.checksum
                    && record.keys.contains(&key)
            })
    }
}

/// Scope-local evidence of exact grants accepted but not yet committed by Codex.
pub(super) struct Evidence {
    path: PathBuf,
    entries: Vec<GrantEvidence>,
    foreign: bool,
}

impl Evidence {
    pub(super) fn read(path: &Path, scope: &ScopeId) -> Result<Self, Diagnostic> {
        let entries: Vec<GrantEvidence> = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                Diagnostic::new("cannot read pending Codex grants", ExitCode::Failure)
                    .cause(error.to_string())
                    .help(format!("delete `{}`", path.display()))
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(AdapterError::io(path, error).into()),
        };
        let foreign = entries.iter().any(|entry| entry.scope != scope.key());
        Ok(Self {
            path: path.into(),
            foreign,
            entries: entries
                .into_iter()
                .filter(|entry| entry.scope == scope.key())
                .collect(),
        })
    }

    fn write(&self) -> Result<(), AdapterError> {
        if self.entries.is_empty() {
            return match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(AdapterError::io(&self.path, error)),
            };
        }
        let bytes = serde_json::to_vec(&self.entries).expect("grant evidence serializes");
        atomic_write(&self.path, &bytes).map_err(|error| AdapterError::io(&self.path, error))
    }

    pub(super) fn clear_committed(
        &mut self,
        owner: &crate::agents::marker::Owner,
    ) -> Result<(), AdapterError> {
        let count = self.entries.len();
        self.entries.retain(|entry| !entry.committed(owner));
        if self.entries.len() != count {
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn prune(&mut self, scope: &ScopeId, lock: &Lock) -> Result<(), AdapterError> {
        let count = self.entries.len();
        self.entries.retain(|entry| {
            lock.packages.iter().any(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|plugin| plugin == entry.plugin)
            })
        });
        if self.entries.len() != count || self.foreign {
            self.foreign = false;
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn accept(&mut self, needed: &[Needed]) -> Result<(), AdapterError> {
        let count = self.entries.len();
        for entry in needed.iter().filter_map(|part| part.grant.as_ref()) {
            if !self.entries.contains(entry) {
                self.entries.push(entry.clone());
            }
        }
        if self.entries.len() != count {
            self.write()?;
        }
        Ok(())
    }

    pub(super) fn grant(
        &mut self,
        adapter: &dyn Adapter,
        env: &AgentEnv,
        scope: &ScopeId,
        wanted: &Desired,
        local: &mut LocalTrust,
        report: &mut Report,
    ) -> Result<bool, AdapterError> {
        let Some(hooks) = adapter.hook_trust() else {
            return Ok(false);
        };
        let count = self.entries.len();
        let owned = adapter.owned(env, scope)?;
        self.entries.retain(|entry| {
            wanted.packages.iter().any(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|key| key == entry.plugin)
                    && package
                        .parts
                        .hooks_for_agent(adapter.agent())
                        .any(|hook| hook.id == entry.hook)
            }) && owned.as_ref().is_none_or(|owner| {
                owner
                    .packages
                    .iter()
                    .find(|p| p.plugin_key == entry.plugin && p.store_checksum == entry.checksum)
                    .is_none_or(|package| package.codex_hook_ids.contains(&entry.hook))
            })
        });
        if self.entries.len() != count {
            self.write()?;
        }
        if !wanted.packages.iter().any(|package| {
            package
                .parts
                .hooks_for_agent(adapter.agent())
                .next()
                .is_some()
        }) {
            return Ok(false);
        }
        if let Some(owner) = &owned {
            self.clear_committed(owner)?;
        }
        let observed = hooks.observe(env, scope)?;
        let user_trusted: Vec<_> = observed
            .trusted
            .into_iter()
            .filter(|record| {
                self.entries.iter().any(|entry| {
                    record.plugin_key == entry.plugin
                        && record.store_checksum == entry.checksum
                        && record
                            .keys
                            .contains(&format!("{}:{}", entry.plugin, entry.hook))
                })
            })
            .collect();
        hooks.remember_user_trust(env, scope, &user_trusted)?;
        if !user_trusted.is_empty()
            && let Some(owner) = adapter.owned(env, scope)?
        {
            self.clear_committed(&owner)?;
        }
        let mut changed = false;
        for item in observed.pending {
            let entry = GrantEvidence {
                scope: scope.key().into(),
                plugin: item.plugin_key.clone(),
                hook: item.hook.id.clone(),
                checksum: item.store_checksum.clone(),
            };
            let package = wanted.packages.iter().find(|package| {
                package.checksum == entry.checksum
                    && scope
                        .plugin_key(&package.name)
                        .is_ok_and(|key| key == entry.plugin)
            });
            if let Some(package) = package
                && self.entries.contains(&entry)
            {
                let approved = ApprovedTrust::new(scope, package, item)?;
                if report
                    .needed
                    .iter()
                    .any(|part| part.grant.as_ref() == Some(&entry))
                {
                    local.confirm_hook(&approved)?;
                } else {
                    local.resume_hook(&approved)?;
                }
                hooks.grant(env, scope, &[approved])?;
                self.entries.retain(|saved| saved != &entry);
                self.write()?;
                changed = true;
            } else {
                let warning = Diagnostic::warning(format!(
                    "Codex hook {:?} has no pending approval",
                    item.hook.id
                ))
                .cause(item.plugin_key);
                if !report.warnings.contains(&warning) {
                    report.warnings.push(warning);
                }
            }
        }
        Ok(changed)
    }
}

pub(crate) fn recovery_only(needed: &[Needed]) -> bool {
    !needed.is_empty() && needed.iter().all(|part| part.recovering_grant)
}

pub(super) fn recovery_warnings(
    needed: &[Needed],
    global: bool,
    raw_hook_ids: bool,
) -> Vec<Diagnostic> {
    let mut packages = BTreeMap::<_, BTreeMap<_, usize>>::new();
    for part in needed {
        *packages
            .entry(&part.package)
            .or_default()
            .entry(part.label(raw_hook_ids))
            .or_default() += 1;
    }
    let sync = Operation::Sync.invocation(global);
    packages.into_iter().map(|(package, hooks)| {
        let labels = hooks.into_iter().map(|(label, count)| {
            if count == 1 { label } else { format!("{label} ({count} hooks)") }
        }).collect::<Vec<_>>().join(", ");
        Diagnostic::warning(format!("{package} still needs Codex hook trust"))
            .cause(labels)
            .help(format!("run `{sync}` in a terminal, or run `{sync} --trust` to approve without a terminal"))
    }).collect()
}

pub(super) fn blocked(
    case: Answer,
    operation: &Operation<'_>,
    needed: &[Needed],
    direct: &crate::manifest::Manifest,
    global: bool,
) -> Diagnostic {
    match case {
        Answer::Declined => {
            let recovery = recovery_only(needed);
            let headline = if recovery {
                "review declined"
            } else {
                "installation declined"
            };
            let mut diagnostic = Diagnostic::new(headline, ExitCode::Failure);
            if recovery {
                let command = Operation::Sync.invocation(global);
                diagnostic = diagnostic.help(format!("run `{command}` to review the hook"));
            }
            if needed.iter().any(|part| {
                part.selector.is_some() && direct.dependencies.contains_key(&part.package)
            }) {
                let help = if matches!(operation, Operation::Add(_)) {
                    "answer s at the prompt to skip a part, or pass `--without <part>`"
                } else {
                    "leave a part out with `without = [...]` in ks.toml"
                };
                diagnostic = diagnostic.help(help);
            }
            for key in needed.iter().map(Needed::key).collect::<BTreeSet<_>>() {
                if crate::manifest::valid_without(&key.selector)
                    && !direct.dependencies.contains_key(&key.package)
                {
                    let scope = if global { " -g" } else { "" };
                    diagnostic = diagnostic.help(format!(
                        "run `ks add {} --without {}{scope}` to exclude this part",
                        super::edit::quote_argument(&key.package),
                        super::edit::quote_argument(&key.selector)
                    ));
                }
            }
            diagnostic
        }
        Answer::Unavailable => {
            let command = operation.invocation(global);
            Diagnostic::new(blocked_headline(needed), ExitCode::Failure).help(format!(
                "run `{command}` in a terminal, or run `{command} --trust`"
            ))
        }
        Answer::Accepted | Answer::Skip(_) => unreachable!("accepted prompts do not block"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOOK: &str = "hooks/hooks.json:session_start:0:0";

    #[test]
    fn prompt_names_every_hook_in_the_event_when_one_was_already_approved() {
        use crate::{
            agents::{PackageKind, PartId, Parts},
            lock::LockedPackage,
            source::SourceId,
        };

        let mut needed = [hook(Case::New)];
        let part = &needed[0];
        let source = SourceId::path("hooky").unwrap();
        let checksum = part.approval.digest.clone();
        let mut approved = part.approval.clone();
        approved.id = "other.json:session_start:0:0".into();
        let package = DesiredPackage {
            name: part.package.clone(),
            version: None,
            source: source.clone(),
            checksum: checksum.clone(),
            tree: PathBuf::new(),
            without: vec![],
            kind: PackageKind::Plugin,
            parts: Parts {
                hooks: [&part.id, &approved.id]
                    .map(|id| PartId {
                        kind: ApprovalKind::Hook,
                        source: crate::executable::PartSource::PluginHook,
                        id: id.clone(),
                    })
                    .into(),
                ..Default::default()
            },
            approvals: vec![],
        };
        let keys = [part.key()];
        let lock = Lock::new(vec![LockedPackage {
            name: part.package.clone(),
            source,
            checksum,
            version: None,
            via: None,
            commit: None,
            dependencies: vec![],
            without: vec![],
            agents: vec![],
            approvals: vec![approved],
            agent_trust: Default::default(),
        }]);
        describe_skip_scope(&mut needed, &keys, &[package], &lock);
        let mut text = Vec::new();
        write_prompt_lines(&mut text, &Theme::plain(80), &needed, &keys, false).unwrap();
        let output = String::from_utf8(text).unwrap();
        assert_eq!(
            output.lines().skip(1).take(2).collect::<Vec<_>>(),
            [
                "  1. hook: session_start (every session_start hook)",
                "    also removes 1 hook you already approved",
            ]
        );
    }

    #[test]
    fn describe_skip_scope_counts_skill_and_command_hooks() {
        use crate::agents::{PackageKind, PartId, Parts};
        for (source, selector, path) in [
            (
                PartSource::SkillFrontmatterHook,
                "skills/demo",
                "skills/demo/SKILL.md",
            ),
            (
                PartSource::CommandFrontmatterHook,
                "commands/demo",
                "commands/demo.md",
            ),
        ] {
            let id = |index| format!("{path}:pre_tool_use:0:{index}");
            let mut reviewed = Needed::fixture(
                "demo",
                None,
                &["claude"],
                ApprovalKind::Hook,
                &id(0),
                "run",
                Case::New,
            );
            reviewed.selector = Some(selector.into());
            let mut approved = reviewed.approval.clone();
            approved.id = id(1);
            let mut parts = [0, 1]
                .map(|index| PartId {
                    kind: ApprovalKind::Hook,
                    source,
                    id: id(index),
                })
                .to_vec();
            if source == PartSource::SkillFrontmatterHook {
                parts.push(PartId {
                    kind: ApprovalKind::Hook,
                    source,
                    id: "skills/demo/reference.md:pre_tool_use:0:0".into(),
                });
            }
            let mut all_reviews = vec![reviewed];
            if let Some(loose) = parts.get(2) {
                let mut review = Needed::fixture(
                    "demo",
                    None,
                    &["claude"],
                    ApprovalKind::Hook,
                    &loose.id,
                    "run",
                    Case::New,
                );
                review.selector = None;
                all_reviews.push(review);
            }
            let package_source = crate::source::SourceId::path("demo").unwrap();
            let checksum = approved.digest.clone();
            let package = DesiredPackage {
                name: "demo".into(),
                version: None,
                source: package_source.clone(),
                checksum: checksum.clone(),
                tree: PathBuf::new(),
                without: vec![],
                kind: PackageKind::Plugin,
                parts: Parts {
                    hooks: parts,
                    ..Parts::default()
                },
                approvals: vec![],
            };
            let lock = Lock::new(vec![crate::lock::LockedPackage {
                name: "demo".into(),
                source: package_source,
                checksum,
                version: None,
                via: None,
                commit: None,
                dependencies: vec![],
                without: vec![],
                agents: vec![],
                approvals: vec![approved],
                agent_trust: Default::default(),
            }]);
            let key = all_reviews[0].key();
            describe_skip_scope(
                &mut all_reviews,
                std::slice::from_ref(&key),
                &[package],
                &lock,
            );
            assert_eq!(all_reviews[0].skip_scope.already_approved, 1);
            let scope = all_reviews[0].skip_scope;
            if source == PartSource::CommandFrontmatterHook {
                assert_eq!(scope.hooks, 2);
                assert!(!scope.has_loose_hooks);
            } else {
                assert_eq!(scope.hooks, 3);
                assert!(scope.has_loose_hooks);
            }
            if let Some(loose) = all_reviews.get(1) {
                assert!(loose.key() != key);
                let mut rendered = Vec::new();
                write_prompt_lines(
                    &mut rendered,
                    &Theme::plain(80),
                    &all_reviews,
                    &[key],
                    false,
                )
                .unwrap();
                let output = String::from_utf8(rendered).unwrap();
                assert!(
                    output
                        .lines()
                        .any(|line| line == "  1. skill demo (2 hooks)"),
                    "{output}"
                );
            }
        }
    }

    fn hook(case: Case) -> Needed {
        Needed::fixture(
            "hooky",
            Some("1.0.0"),
            &["claude", "codex"],
            ApprovalKind::Hook,
            HOOK,
            "${PLUGIN_ROOT}/bin/demo-hook.sh",
            case,
        )
    }

    fn mcp(case: Case) -> Needed {
        Needed::fixture(
            "hooky",
            Some("1.0.0"),
            &["claude", "codex"],
            ApprovalKind::Mcp,
            "demo-mcp",
            "python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py",
            case,
        )
    }

    fn review_lines(needed: &[Needed], verbose: bool) -> Vec<String> {
        let mut out = Vec::new();
        write_review_lines(&mut out, &Theme::plain(80), needed, verbose).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_review_groups_parts_by_package_with_short_lines() {
        assert_eq!(
            review_lines(&[hook(Case::New), mcp(Case::New)], false),
            [
                "hooky 1.0.0, for Claude Code and Codex:",
                "  hook: session_start (hooks/hooks.json) runs `${PLUGIN_ROOT}/bin/demo-hook.sh`",
                "    new",
                "    does not say what it may do: assume it can read and write anything and reach any server",
                "  MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`",
                "    new",
                "    does not say what it may do: assume it can read and write anything and reach any server",
            ]
        );
    }

    #[test]
    fn skip_prompt_shows_one_folder_line_below_the_package_header() {
        let folder = (PathBuf::from("/work/team skills"), "../team skills".into());
        let mut hook = hook(Case::New);
        hook.folder = Some(folder.clone());
        let mut mcp = mcp(Case::New);
        mcp.folder = Some(folder);
        let skippable = [hook.key(), mcp.key()];
        let mut out = Vec::new();

        write_prompt_lines(&mut out, &Theme::plain(80), &[hook, mcp], &skippable, false).unwrap();

        let output = String::from_utf8(out).unwrap();
        let folder_lines: Vec<_> = output
            .lines()
            .filter(|line| line.starts_with("  from the folder "))
            .collect();
        assert_eq!(
            folder_lines,
            ["  from the folder /work/team skills (declared as ../team skills)"]
        );
        assert_eq!(
            output.lines().take(2).collect::<Vec<_>>(),
            ["hooky 1.0.0, for Claude Code and Codex:", folder_lines[0]]
        );
    }

    #[test]
    fn review_shows_one_folder_line_per_package_across_agent_sets() {
        let folder = (PathBuf::from("/work/team skills"), "../team skills".into());
        let mut claude = hook(Case::New);
        claude.agents = vec!["claude"];
        claude.folder = Some(folder.clone());
        let mut codex = mcp(Case::New);
        codex.agents = vec!["codex"];
        codex.folder = Some(folder.clone());
        let mut other = hook(Case::New);
        other.package = "other".into();
        other.agents = vec!["claude"];
        other.folder = Some(folder);

        let lines = review_lines(&[claude, other, codex], false);
        let headers_and_folders: Vec<_> = lines
            .iter()
            .filter(|line| !line.starts_with(' ') || line.starts_with("  from the folder "))
            .map(String::as_str)
            .collect();
        assert_eq!(
            headers_and_folders,
            [
                "hooky 1.0.0, for Claude Code:",
                "  from the folder /work/team skills (declared as ../team skills)",
                "other 1.0.0, for Claude Code:",
                "  from the folder /work/team skills (declared as ../team skills)",
                "hooky 1.0.0, for Codex:",
            ]
        );
    }

    #[test]
    fn review_shows_the_entire_sanitized_resolved_folder_path() {
        let parent = format!("/work/{}", "a".repeat(250));
        let mut part = hook(Case::New);
        part.folder = Some((
            format!("{parent}/team\u{202e} skills").into(),
            "../skills".into(),
        ));

        let lines = review_lines(&[part], false);
        assert_eq!(
            lines[1],
            format!("  from the folder {parent}/team skills (declared as ../skills)")
        );
    }

    #[test]
    fn raw_part_ids_appear_only_with_verbose() {
        let lines = review_lines(&[hook(Case::New)], true);
        assert_eq!(
            lines[1],
            "  hook: hooks/hooks.json:session_start:0:0 runs `${PLUGIN_ROOT}/bin/demo-hook.sh`"
        );
        assert!(!review_lines(&[hook(Case::New)], false)[1].contains(":0:0"));
    }

    #[test]
    fn each_package_and_agent_set_gets_its_own_header() {
        let mut other = mcp(Case::Local);
        other.package = "other".into();
        other.version = None;
        other.agents = vec!["codex"];
        let lines = review_lines(&[hook(Case::New), other, mcp(Case::New)], false);
        assert_eq!(lines[0], "hooky 1.0.0, for Claude Code and Codex:");
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.ends_with(':') && !line.starts_with(' '))
                .collect::<Vec<_>>(),
            [
                "hooky 1.0.0, for Claude Code and Codex:",
                "other (untagged), for Codex:"
            ]
        );
        assert!(lines.contains(&"    the lock approves this; confirm it on this machine".into()));
    }

    #[test]
    fn the_reason_explains_an_unchanged_approval_that_still_needs_confirmation() {
        let mut changed = hook(Case::New);
        changed.set_history(History::Changed {
            approved: "1.0.0".into(),
            reason: ChangeReason::Changed,
            powers_changed: false,
        });
        let mut unchanged = mcp(Case::New);
        unchanged.set_history(History::Unchanged {
            approved: "1.0.0".into(),
        });
        let lines = review_lines(&[changed, unchanged, hook(Case::Codex)], false);
        assert!(lines.contains(&"    changed since you approved 1.0.0".into()));
        assert!(lines.contains(&format!("    {}", Case::Local.description())));
        assert!(lines.contains(&"    this hook needs a Codex trust grant".into()));
    }

    #[test]
    fn a_hook_type_ks_cannot_show_and_an_http_mcp_server_read_in_words() {
        let odd = Needed::fixture(
            "hooky",
            None,
            &["codex"],
            ApprovalKind::Hook,
            HOOK,
            "hook type not a command: prompt",
            Case::New,
        );
        let remote = Needed::fixture(
            "hooky",
            None,
            &["codex"],
            ApprovalKind::Mcp,
            "remote",
            "https://example.test/mcp",
            Case::New,
        );
        let lines = review_lines(&[odd, remote], false);
        assert_eq!(
            lines[1],
            "  hook: session_start (hooks/hooks.json) is a `prompt` hook that ks cannot show"
        );
        assert_eq!(
            lines[4],
            "  MCP server: remote connects to `https://example.test/mcp`"
        );
    }

    #[test]
    fn declining_sync_or_update_points_to_the_existing_manifest() {
        let manifest =
            crate::manifest::parse("[dependencies]\nhooky = { path = 'hooky' }\n").unwrap();
        for operation in [
            Operation::Sync,
            Operation::Update(crate::resolve::lockgen::UpgradeSpec::All),
        ] {
            let result = blocked(
                Answer::Declined,
                &operation,
                &[hook(Case::New)],
                &manifest,
                false,
            );
            assert_eq!(
                result.help,
                ["leave a part out with `without = [...]` in ks.toml"]
            );
        }
    }

    #[test]
    fn the_unattended_error_names_the_parts_that_need_confirmation() {
        let one = blocked(
            Answer::Unavailable,
            &Operation::Sync,
            &[hook(Case::New)],
            &Default::default(),
            false,
        );
        assert_eq!(
            one.headline,
            "hooky's hook needs confirmation on this machine"
        );
        let two = blocked(
            Answer::Unavailable,
            &Operation::Sync,
            &[hook(Case::New), mcp(Case::New)],
            &Default::default(),
            false,
        );
        assert_eq!(
            two.headline,
            "hooky's hook and MCP server need confirmation on this machine"
        );
        assert_eq!(
            two.help,
            ["run `ks sync` in a terminal, or run `ks sync --trust`"]
        );
        let mut other = hook(Case::New);
        other.package = "other".into();
        let many = blocked(
            Answer::Unavailable,
            &Operation::Sync,
            &[hook(Case::New), hook(Case::Local), other],
            &Default::default(),
            false,
        );
        assert_eq!(
            many.headline,
            "hooky's 2 hooks and other's hook need confirmation on this machine"
        );
    }

    macro_rules! blocked_kind {
        ($test:ident, $kind:ident, $id:literal, $noun:literal) => {
            #[test]
            fn $test() {
                let part = Needed::fixture(
                    "demo",
                    None,
                    &["claude"],
                    ApprovalKind::$kind,
                    $id,
                    "fixture",
                    Case::New,
                );
                assert_eq!(
                    blocked_headline(&[part]),
                    concat!("demo's ", $noun, " needs confirmation on this machine"),
                );
            }
        };
    }

    blocked_kind!(lsp_only_blocked_headline, Lsp, "pyright", "language server");
    blocked_kind!(monitor_only_blocked_headline, Monitor, "watch", "monitor");
    blocked_kind!(
        module_only_blocked_headline,
        Module,
        "code/mod.js",
        "module"
    );
    blocked_kind!(
        setting_only_blocked_headline,
        Setting,
        "statusLine",
        "status line"
    );

    #[test]
    fn a_copied_grant_file_never_authorizes_the_same_package_in_another_project() {
        let dir = tempfile::tempdir().unwrap();
        let first = ScopeId::project(dir.path()).unwrap();
        let project = dir.path().join("second");
        fs::create_dir(&project).unwrap();
        let second = ScopeId::project(&project).unwrap();
        let path = project.join("pending-hook-grants.json");
        let entry = GrantEvidence {
            scope: first.key().into(),
            plugin: first.plugin_key("demo").unwrap(),
            hook: "hooks/hooks.json:session_start:0:0".into(),
            checksum: format!("sha256:{}", "1".repeat(64)).parse().unwrap(),
        };
        fs::write(
            &path,
            serde_json::to_vec(std::slice::from_ref(&entry)).unwrap(),
        )
        .unwrap();
        assert_eq!(Evidence::read(&path, &first).unwrap().entries, [entry]);
        let mut evidence = Evidence::read(&path, &second).unwrap();
        assert!(evidence.entries.is_empty());
        evidence.prune(&second, &Lock::new(Vec::new())).unwrap();
        assert!(!path.exists());
        fs::write(&path, "{").unwrap();
        let error = Evidence::read(&path, &second).err().unwrap();
        assert_eq!(error.help, [format!("delete `{}`", path.display())]);
    }
}
