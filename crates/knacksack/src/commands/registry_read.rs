use std::{
    collections::BTreeMap,
    io::{self, Write},
};

use knacksack_index::code::read_parts;
use serde_json::{Value, json};

use crate::{
    ExitCode, Globals,
    agents::{Agent, parts::unsupported_codex_hook_event},
    executable::{PartSource, Runs, runs, runs_on_any},
    lock::{Approval, ApprovalKind, LockedPackage, approval_manifest},
    output::{
        code::{self, CodeView, MarkdownShell, part_findings},
        diagnostic::Diagnostic,
        powers::write_review,
        sanitize::text,
        sync,
        theme::Theme,
    },
    registry::{
        PackageFile, PackageKey, UNDECLARED_CONTENT_FLAG, YankKind, cooling_elapsed,
        undeclared_flag,
    },
    registry_client::{RegistryClient, Transport},
    sandbox::{
        capability::Capability,
        part::{self, Launch, Run, State, States},
    },
    store::{Store, StoreEnv, cache_dir},
    sync::{
        desired,
        trust::{
            ReviewSection, locked_part_runs_on, locked_review_sections, write_review_sections,
        },
    },
};

const SEARCH_LIMIT: usize = 20;

pub(super) fn run_search(globals: &Globals, query: &str) -> ExitCode {
    let result = RegistryClient::from_process().and_then(|client| search(&client, query));
    let matches = match result {
        Ok(matches) => matches,
        Err(error) => return super::report_sanitized(globals, &error),
    };
    let mut out = io::stdout().lock();
    if globals.json {
        let rows: Vec<_> = matches
            .packages
            .iter()
            .map(PackageView::search_json)
            .collect();
        let _ = writeln!(out, "{}", json!(rows));
    } else {
        for package in &matches.packages {
            let _ = package.write_search(&mut out);
        }
    }
    if matches.omitted != 0 {
        let _ = writeln!(
            io::stderr().lock(),
            "note: {} more packages matched",
            matches.omitted
        );
    } else if matches.packages.is_empty() && !globals.json && !globals.quiet {
        let _ = writeln!(io::stderr().lock(), "No matching registry packages");
    }
    ExitCode::Success
}

pub(super) fn run_info(globals: &Globals, name: &str, local: bool) -> ExitCode {
    if local {
        return local_info(globals, name)
            .unwrap_or_else(|error| super::report_sanitized(globals, &error));
    }
    let result = RegistryClient::from_process().and_then(|client| info(&client, name));
    let packages = match result {
        Ok(packages) => packages,
        Err(error) => return super::report_sanitized(globals, &error),
    };
    let short = (!name.contains('/')).then_some(name);
    let theme = Theme::for_stdout(globals);
    let mut out = io::stdout().lock();
    if globals.json {
        let packages: Vec<_> = packages.iter().map(PackageView::info_json).collect();
        let _ = writeln!(
            out,
            "{}",
            json!({"status": "ok", "short": short, "packages": packages})
        );
    } else {
        if let Some(short) = short {
            let status = if packages.len() > 1 {
                " (ambiguous)"
            } else {
                ""
            };
            let _ = writeln!(out, "Registry candidates for {}{status}", text(short));
        }
        for package in &packages {
            let _ = package.write_info(&mut out, &theme, globals.verbose > 0);
        }
    }
    ExitCode::Success
}

struct LocalPart<'a> {
    label: String,
    review_detail: Option<String>,
    approval: Approval,
    source: PartSource,
    codex_ignores_event: bool,
    path: Option<&'a str>,
    declared: Option<knacksack_index::powers::PowerTable>,
    code: Option<CodeView<'a>>,
    sandbox: States,
}

fn local_info(globals: &Globals, name: &str) -> Result<ExitCode, Diagnostic> {
    let paths = super::scope::require_paths(globals, "info")?;
    let lock = super::scope::read_lock(&paths.lock)?
        .ok_or_else(|| Diagnostic::new("no ks.lock found", ExitCode::Failure))?;
    let package = lock
        .packages
        .iter()
        .find(|package| package.name == name)
        .ok_or_else(|| {
            Diagnostic::new(
                format!("package {name:?} is missing from ks.lock"),
                ExitCode::Failure,
            )
        })?;
    let store = cache_dir(&StoreEnv::from_process())
        .and_then(Store::open)
        .ok();
    let manifest_dir = paths.manifest.parent().expect("scope has a parent");
    let sandbox = super::scope::sandbox_status(globals, &paths)?;
    let theme = Theme::for_stdout(globals);
    let entries = super::scope::verified_package_entries(store.as_ref(), manifest_dir, package);
    if let Some(entries) = entries {
        let (kind, executable) = super::scope::local_parts(&entries, package).map_err(|error| {
            Diagnostic::new(super::scope::PARTS_UNREADABLE, ExitCode::Failure)
                .cause(error.to_string())
        })?;
        let manifest = approval_manifest(&entries).map_err(|error| {
            Diagnostic::new("cannot read the package manifest", ExitCode::Failure).cause(error)
        })?;
        let markdown_shell = code::markdown_shell(
            &entries,
            kind,
            desired::targets(package, Agent::Claude),
            &package.without,
        );
        let requested: Vec<_> = executable
            .parts
            .iter()
            .filter(|part| {
                [Agent::Claude, Agent::Codex].into_iter().any(|agent| {
                    desired::targets(package, agent) && locked_part_runs_on(part, agent)
                })
            })
            .collect();
        let findings: BTreeMap<_, _> = requested
            .iter()
            .zip(read_parts(&entries, &executable, &requested))
            .map(|(part, findings)| {
                (
                    (ApprovalKind::from(part.kind), part.id.as_str()),
                    part_findings(part, findings),
                )
            })
            .collect();
        let parts = executable.parts.iter().map(|part| {
            let (approval, declaration) = Approval::for_part(part, &manifest);
            let table = declaration.map(crate::manifest::Powers::table);
            LocalPart {
                code: findings
                    .get(&(approval.kind, part.id.as_str()))
                    .map(CodeView::from),
                label: super::scope::local_part_label(kind, part, globals.verbose > 0),
                review_detail: Some(crate::agents::parts::execution_detail(part)),
                approval,
                source: part.source,
                codex_ignores_event: unsupported_codex_hook_event(part).is_some(),
                path: Some(&part.definition_path),
                sandbox: sandbox.states(package, part, table.as_ref()),
                declared: table,
            }
        });
        let review = (!globals.json).then(|| {
            locked_review_sections(
                &theme,
                package,
                (&lock, manifest_dir),
                (&executable.parts, &manifest, &sandbox),
                &findings,
                &markdown_shell,
                globals.verbose > 0,
            )
        });
        return Ok(render_local_info(
            globals,
            &theme,
            package,
            parts,
            review,
            &markdown_shell,
        ));
    }

    let mut parts = package
        .approvals
        .iter()
        .filter(|approval| {
            !package
                .without
                .iter()
                .any(|selector| approval.excluded_by(selector))
        })
        .map(|approval| LocalPart {
            label: sync::part_label(approval.kind, &approval.id, None, globals.verbose > 0),
            review_detail: None,
            approval: approval.clone(),
            source: PartSource::from_approval(approval.kind, &approval.id),
            codex_ignores_event: false,
            path: None,
            declared: None,
            code: None,
            sandbox: States::default(),
        })
        .peekable();
    let scope = if globals.global { " -g" } else { "" };
    let listed = if parts.peek().is_some() {
        "only recorded approvals are available"
    } else {
        "no executable parts can be listed"
    };
    sync::notices(
        globals,
        &[],
        &[format!(
            "{} package tree is unavailable or has changed, so {listed}. Run `ks sync{scope}` to refresh it",
            package.name
        )],
    );
    Ok(render_local_info(
        globals,
        &theme,
        package,
        parts,
        None,
        &[],
    ))
}

fn part_agents(source: PartSource, targets: &[Agent]) -> Vec<Agent> {
    [Agent::Claude, Agent::Codex]
        .into_iter()
        .filter(|&agent| {
            (targets.is_empty() || targets.contains(&agent)) && runs(agent, source) == Runs::Yes
        })
        .collect()
}

fn ignored_reason(source: PartSource, targets: &[Agent], agents: &[Agent]) -> Option<&'static str> {
    if !agents.is_empty() {
        return None;
    }
    let agent = targets.first().copied().unwrap_or(Agent::Claude);
    match runs(agent, source) {
        Runs::No(reason) => Some(reason),
        Runs::Yes => None,
    }
}

fn render_local_info<'a>(
    globals: &Globals,
    theme: &Theme,
    package: &LockedPackage,
    parts: impl Iterator<Item = LocalPart<'a>>,
    review: Option<Vec<ReviewSection>>,
    markdown_shell: &[MarkdownShell],
) -> ExitCode {
    if globals.json {
        let mut result = sync::package(package);
        result["executables"] = json!(parts.map(|part| {
            let agents = part_agents(part.source, &package.agents);
            let mut fields = json!({
                "kind": part.approval.kind.as_str(), "id": part.approval.id, "digest": part.approval.digest,
                "powers": (!agents.is_empty()).then_some(part.approval.powers),
                "declared": part.declared, "path": part.path,
                "agents": agents.iter().map(|agent| agent.as_str()).collect::<Vec<_>>(),
                "ignored_reason": ignored_reason(part.source, &package.agents, &agents),
                "code": part.code,
            });
            part.sandbox.add_json_fields(&mut fields);
            fields
        }).collect::<Vec<_>>());
        if !markdown_shell.is_empty() {
            result["markdown_shell"] = json!(markdown_shell);
        }
        return sync::data(globals, json!({"package": result}));
    }
    let _ = write_local_info(
        &mut io::stdout().lock(),
        theme,
        package,
        parts,
        globals.verbose > 0,
        review.as_deref(),
    );
    ExitCode::Success
}

fn write_local_info<'a>(
    out: &mut impl Write,
    theme: &Theme,
    package: &LockedPackage,
    parts: impl Iterator<Item = LocalPart<'a>>,
    verbose: bool,
    review: Option<&[ReviewSection]>,
) -> io::Result<()> {
    if let Some(review) = review {
        write_review_sections(out, theme, review)?;
    } else {
        writeln!(
            out,
            "{} {}",
            text(&package.name),
            crate::sync::diff::revision(package)
        )?;
        writeln!(out, "  Source: {}", text(package.source.as_str()))?;
    }
    let mut separate_details = review.is_some();
    for part in parts {
        let approval = &part.approval;
        let mut agents = part_agents(part.source, &package.agents);
        if part.codex_ignores_event {
            agents.retain(|&agent| agent != Agent::Codex);
        }
        let reason = if part.codex_ignores_event && agents.is_empty() {
            Some("Codex does not load this")
        } else {
            ignored_reason(part.source, &package.agents, &agents)
        };
        if review.is_some() && !verbose && reason.is_none() {
            continue;
        }
        if separate_details {
            writeln!(out)?;
            separate_details = false;
        }
        write!(out, "  {}", text(&part.label))?;
        if let Some(reason) = reason {
            let status = if runs_on_any(part.source) {
                "not run"
            } else {
                "not asked about"
            };
            writeln!(out, ": {status}; {reason}")?;
            continue;
        }
        if let [agent] = agents.as_slice() {
            write!(out, ", {} only", agent.display_name())?;
        }
        writeln!(out)?;
        if let Some(detail) = &part.review_detail {
            writeln!(out, "    {detail}")?;
        }
        if verbose {
            writeln!(
                out,
                "    Digest: {}\n    Powers digest: {}",
                approval.digest, approval.powers
            )?;
        }
    }
    Ok(())
}

struct Matches {
    packages: Vec<PackageView>,
    omitted: usize,
}

fn search<T: Transport>(client: &RegistryClient<T>, query: &str) -> Result<Matches, Diagnostic> {
    let query = query.to_ascii_lowercase();
    let mut keys: Vec<_> = client
        .snapshot_package_keys()?
        .into_iter()
        .filter(|key| key.to_string().contains(&query))
        .collect();
    keys.sort_unstable();
    let omitted = keys.len().saturating_sub(SEARCH_LIMIT);
    keys.truncate(SEARCH_LIMIT);
    let mut packages = read_packages(client, keys)?;
    packages.retain(|package| !package.file.is_delisted());
    Ok(Matches { packages, omitted })
}

fn info<T: Transport>(
    client: &RegistryClient<T>,
    name: &str,
) -> Result<Vec<PackageView>, Diagnostic> {
    let keys = if name.contains('/') {
        vec![name.parse::<PackageKey>().map_err(|error| {
            Diagnostic::new("invalid registry package", ExitCode::Failure).cause(error.to_string())
        })?]
    } else {
        let mut keys = client
            .short_name_hint(name)?
            .map_or_else(Vec::new, |hint| hint.candidates);
        if keys.is_empty() {
            return Err(
                Diagnostic::new("no registry candidates found", ExitCode::Failure)
                    .cause(format!(
                        "no signed short-name hint lists candidates for {name:?}"
                    ))
                    .help("use `ks search` or pass the full owner/name to `ks info`"),
            );
        }
        keys.sort_unstable();
        keys
    };
    read_packages(client, keys)
}

fn read_packages<T: Transport>(
    client: &RegistryClient<T>,
    keys: Vec<PackageKey>,
) -> Result<Vec<PackageView>, Diagnostic> {
    let now = client.effective_now()?;
    let cooling_days = client.cooling_days()?;
    keys.into_iter()
        .map(|key| {
            let file = client.package_file(&key)?.ok_or_else(|| {
                Diagnostic::new(
                    format!("registry package {key} was not found"),
                    ExitCode::Failure,
                )
                .help("use `ks search` to list registry packages")
            })?;
            let cooling = !cooling_elapsed(file.created_at, now, cooling_days);
            let malware = file
                .versions
                .values()
                .any(|state| state.yank == Some(YankKind::Malware));
            Ok(PackageView {
                file,
                cooling,
                malware,
            })
        })
        .collect()
}

struct PackageView {
    file: PackageFile,
    cooling: bool,
    malware: bool,
}

impl PackageView {
    fn write_markers(&self, out: &mut impl Write) -> io::Result<()> {
        for (set, label) in [
            (self.cooling, "in cooling"),
            (self.file.delisted, "delisted"),
            (self.malware, "malware"),
        ] {
            if set {
                write!(out, " [{label}]")?;
            }
        }
        Ok(())
    }

    /// Whether any resolvable version contains a declared or undeclared part of each kind.
    fn executable_markers(&self) -> [(bool, &'static str); ApprovalKind::ALL.len()] {
        ApprovalKind::ALL.map(|kind| {
            let flag = undeclared_flag(kind);
            let present = self.file.resolvable_versions().any(|(_, state)| {
                state
                    .record
                    .executables
                    .iter()
                    .any(|part| part.kind == kind)
                    || state
                        .record
                        .checks
                        .flagged
                        .iter()
                        .any(|text| text.starts_with(flag))
            });
            (present, kind.as_str())
        })
    }

    fn write_search(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out, "{}", self.file.key)?;
        let latest = self.file.resolvable_versions().next_back();
        if let Some((version, _)) = latest {
            write!(out, " {version}")?;
        }
        self.write_markers(out)?;
        for (present, label) in self.executable_markers() {
            if present {
                write!(out, " [{label}]")?;
            }
        }
        if let Some(description) = latest.and_then(|(_, state)| state.record.description.as_deref())
        {
            write!(out, "  {}", text(description))?;
        }
        writeln!(out)
    }

    fn search_json(&self) -> Value {
        let latest = self.file.resolvable_versions().next_back();
        let mut row = json!({
            "package": self.file.key.to_string(),
            "version": latest.map(|(version, _)| version),
            "description": latest.and_then(|(_, state)| state.record.description.as_deref()),
            "in_cooling": self.cooling,
            "delisted": self.file.delisted,
            "malware": self.malware,
        });
        for (present, label) in self.executable_markers() {
            let key = if label == "hook" { "hooks" } else { label };
            row[key] = json!(present);
        }
        row
    }

    /// Plain summary by default; `verbose` adds the full commit, numeric IDs, raw
    /// executable IDs and digests.
    fn write_info(&self, out: &mut impl Write, theme: &Theme, verbose: bool) -> io::Result<()> {
        let newest_resolvable = self.file.resolvable_versions().next_back().map(|(v, _)| v);
        write!(out, "{}", self.file.key)?;
        self.write_markers(out)?;
        writeln!(out)?;
        if let Some((version, state)) = self.file.versions.last_key_value() {
            let commit = state.record.commit.to_string();
            let commit = if verbose {
                commit.as_str()
            } else {
                commit.get(..7).unwrap_or(&commit)
            };
            writeln!(
                out,
                "  Latest version: {version}\n  Source: {}\n  Commit: {commit}",
                text(state.record.source.as_str()),
            )?;
        }
        writeln!(out, "  Created: {}", self.file.created_at)?;
        if verbose {
            let (owner_id, repo_id) = self.file.latest_ids();
            writeln!(out, "  Owner ID: {owner_id}\n  Repository ID: {repo_id}")?;
        }
        for (version, state) in &self.file.versions {
            write!(out, "  {version}")?;
            if let Some(kind) = state.yank {
                write!(out, " [{}]", yank_name(kind))?;
            }
            if let Some(reason) = &state.yank_reason {
                write!(out, "  {}", text(reason))?;
            }
            writeln!(out)?;
            if let Some(description) = &state.record.description {
                writeln!(out, "    {}", text(description))?;
            }
            for part in &state.record.executables {
                if verbose {
                    writeln!(
                        out,
                        "    {} {}\n      Digest: {}\n      Powers digest: {}",
                        part.kind.as_str(),
                        text(&part.id),
                        part.digest,
                        part.powers
                    )?;
                    write_review(out, theme, "      ", Some(&part.declared), true)?;
                } else {
                    let agents = part_agents(PartSource::from_approval(part.kind, &part.id), &[]);
                    write!(out, "    {}", text(&executable_line(part.kind, &part.id)))?;
                    if let [agent] = agents.as_slice() {
                        write!(out, " ({})", agent.display_name())?;
                    }
                    writeln!(out)?;
                    if newest_resolvable == Some(version) {
                        write_review(out, theme, "      ", Some(&part.declared), false)?;
                    }
                }
                crate::output::sandbox::write(
                    out,
                    theme,
                    "      ",
                    &registry_sandbox(&part.declared),
                    None,
                )?;
            }
            for flag in &state.record.checks.flagged {
                // The content digest is for -v and --json, like other digests.
                if !verbose && flag.starts_with(UNDECLARED_CONTENT_FLAG) {
                    continue;
                }
                let label = undeclared_flag_label(flag);
                let line = if verbose { flag } else { label.unwrap_or(flag) };
                writeln!(out, "    Flag: {}", text(line))?;
                if label.is_some() {
                    write_review(out, theme, "      ", None, false)?;
                }
            }
        }
        Ok(())
    }

    fn info_json(&self) -> Value {
        let versions: Vec<_> = self.file.versions.iter().map(|(version, state)| {
            let record = &state.record;
            let executables: Vec<_> = record.executables.iter().map(|part| json!({
                "kind": part.kind.as_str(), "id": part.id, "digest": part.digest, "powers": part.powers, "declared": part.declared,
                "sandbox": registry_sandbox(&part.declared),
            })).collect();
            json!({
                "version": version, "source": record.source.as_str(), "commit": record.commit,
                "description": record.description, "yank": state.yank.map(yank_name), "yank_reason": state.yank_reason,
                "executables": executables, "checks": {"flagged": record.checks.flagged},
            })
        }).collect();
        let latest = self.file.versions.last_key_value();
        let (owner_id, repo_id) = self.file.latest_ids();
        json!({
            "package": self.file.key.to_string(), "source": latest.map(|(_, state)| state.record.source.as_str()),
            "latest_version": latest.map(|(version, _)| version), "commit": latest.map(|(_, state)| &state.record.commit),
            "created_at": self.file.created_at.to_string(), "owner_id": owner_id, "repo_id": repo_id,
            "in_cooling": self.cooling, "delisted": self.file.delisted, "malware": self.malware, "versions": versions,
        })
    }
}

fn registry_sandbox(table: &crate::powers::PowerTable) -> State {
    part::state(Capability::detect(), Run::On, Launch::Unknown, Some(table))
}

/// Read an executable ID as a person would. A hook ID is
/// `<hooks file>:<event>:<group>:<hook>` and an MCP ID is the server name. An ID that
/// does not fit falls back to the raw text.
fn executable_line(kind: ApprovalKind, id: &str) -> String {
    crate::output::sync::executable_label(kind, id)
}

pub(super) fn undeclared_flag_label(flag: &str) -> Option<&'static str> {
    let kind = ApprovalKind::ALL
        .into_iter()
        .find(|&kind| flag.starts_with(undeclared_flag(kind)))?;
    Some(match kind {
        ApprovalKind::Hook => "undeclared hooks",
        ApprovalKind::Mcp => "undeclared MCP servers",
        ApprovalKind::Lsp => "undeclared language servers",
        ApprovalKind::Monitor => "undeclared monitors",
        ApprovalKind::Module => "undeclared modules",
        ApprovalKind::Setting => "undeclared status lines",
    })
}

fn yank_name(kind: YankKind) -> &'static str {
    match kind {
        YankKind::Yank => "yank",
        YankKind::Malware => "malware",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry_client::client_tests::signed_client;

    #[test]
    fn executables_read_as_a_person_would() {
        assert_eq!(
            executable_line(ApprovalKind::Hook, "hooks/hooks.json:pre_tool_use:0:1"),
            "hook: pre_tool_use (hooks/hooks.json)"
        );
        assert_eq!(
            executable_line(ApprovalKind::Mcp, "files"),
            "MCP server: files"
        );
        assert_eq!(executable_line(ApprovalKind::Hook, "setup"), "hook: setup");
        for (kind, id, expected) in [
            (ApprovalKind::Lsp, "pyright", "language server: pyright"),
            (ApprovalKind::Monitor, "watch", "monitor: watch"),
            (ApprovalKind::Module, "code/mod.js", "module: code/mod.js"),
            (
                ApprovalKind::Setting,
                "statusLine",
                "status line: statusLine",
            ),
        ] {
            assert_eq!(executable_line(kind, id), expected);
        }
    }

    #[test]
    fn search_marks_a_package_whose_hook_or_server_files_declare_no_table() {
        let temp = tempfile::tempdir().unwrap();
        let original = include_str!("../../tests/fixtures/registry/good.jsonl").replace(
            r#""flagged":[]"#,
            r#""flagged":["undeclared mcp: .mcp.json"]"#,
        );
        let sparse = vec![("v1/p/team/alpha.jsonl".into(), original.into_bytes())];
        let client = signed_client(&temp.path().join("state"), sparse);
        let found = info(&client, "team/alpha").unwrap();
        // The fixture's own hook still shows, and the flag adds the server marker.
        assert_eq!(found[0].executable_markers()[1], (true, "mcp"));
        assert_eq!(found[0].search_json()["mcp"], true);
    }

    #[test]
    fn search_marks_new_executable_kinds_from_records_and_flags() {
        let temp = tempfile::tempdir().unwrap();
        let original = include_str!("../../tests/fixtures/registry/good.jsonl")
            .replace(r#""kind":"hook","id":"setup""#, r#""kind":"lsp","id":"pyright""#)
            .replace(
                r#""flagged":[]"#,
                r#""flagged":["undeclared monitors: watch","undeclared modules: code/mod.js","undeclared settings: statusLine"]"#,
            );
        let client = signed_client(
            &temp.path().join("state"),
            vec![("v1/p/team/alpha.jsonl".into(), original.into_bytes())],
        );
        let found = info(&client, "team/alpha").unwrap();
        let mut search = Vec::new();
        found[0].write_search(&mut search).unwrap();
        assert!(
            String::from_utf8(search)
                .unwrap()
                .contains("[lsp] [monitor] [module] [setting]")
        );
        for key in ["lsp", "monitor", "module", "setting"] {
            assert_eq!(found[0].search_json()[key], true);
        }
    }

    #[test]
    fn info_hides_undeclared_ids_and_content_digest_unless_verbose_and_json_keeps_them() {
        let temp = tempfile::tempdir().unwrap();
        let digest = format!("{UNDECLARED_CONTENT_FLAG}sha256:{}", "ab".repeat(32));
        let flags = [
            digest.as_str(),
            "undeclared hooks: hooks/hooks.json:pre_tool_use:0:0",
            "undeclared mcp: files",
            "undeclared lsp: pyright",
            "undeclared monitors: watch",
            "undeclared modules: code/mod.js",
            "undeclared settings: statusLine",
            "network: example.sh:2",
        ];
        let original = include_str!("../../tests/fixtures/registry/good.jsonl").replacen(
            r#""flagged":[]"#,
            &format!(r#""flagged":{}"#, json!(flags)),
            1,
        );
        let sparse = vec![("v1/p/team/alpha.jsonl".into(), original.into_bytes())];
        let client = signed_client(&temp.path().join("state"), sparse);
        let found = info(&client, "team/alpha").unwrap();
        let flag_lines = |verbose: bool| {
            let mut out = Vec::new();
            found[0]
                .write_info(&mut out, &Theme::plain(80), verbose)
                .unwrap();
            String::from_utf8(out)
                .unwrap()
                .lines()
                .filter(|line| line.starts_with("    Flag: "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        found[0]
            .write_info(&mut out, &Theme::coloured(80), false)
            .unwrap();
        assert!(String::from_utf8(out).unwrap().contains(concat!(
            "    Flag: undeclared MCP servers\n",
            "      \x1b[1m\x1b[33mdoes not say what it may do: assume it can read and write anything and reach any server\x1b[0m\n",
        )));
        assert_eq!(
            flag_lines(false),
            [
                "    Flag: undeclared hooks",
                "    Flag: undeclared MCP servers",
                "    Flag: undeclared language servers",
                "    Flag: undeclared monitors",
                "    Flag: undeclared modules",
                "    Flag: undeclared status lines",
                "    Flag: network: example.sh:2",
            ]
        );
        assert_eq!(
            flag_lines(true),
            flags.map(|flag| format!("    Flag: {flag}"))
        );
        assert_eq!(
            found[0].info_json()["versions"][0]["checks"]["flagged"],
            json!(flags)
        );
    }

    #[test]
    fn search_limits_results_and_info_exposes_yanks_and_sanitizes_human_text() {
        let temp = tempfile::tempdir().unwrap();
        let fixture = include_str!("../../tests/fixtures/registry/good.jsonl");
        let original = fixture
            .replace("Test package", r"Test\u001b package")
            .replace("malware found", r"malware\u202e found");
        let listed = fixture
            .split_inclusive('\n')
            .filter(|line| !line.contains(r#""type":"delist""#))
            .collect::<String>()
            .replace(r#""name":"alpha""#, r#""name":"tool00""#);
        let mut sparse = vec![(
            "v1/s/alpha.json".into(),
            br#"{"v":1,"short":"alpha","candidates":[{"owner":"team","name":"alpha"}]}"#.to_vec(),
        )];
        sparse.push(("v1/p/team/alpha.jsonl".into(), original.into_bytes()));
        sparse.push(("v1/p/team/tool00.jsonl".into(), listed.into_bytes()));
        for index in 1..21 {
            let name = format!("tool{index:02}");
            let contents = if index == 20 {
                "invalid package file".to_owned()
            } else {
                format!(
                    r#"{{"v":1,"type":"identity","owner":"team","name":"{name}","owner_id":11,"repo_id":22,"created_at":"2026-12-11T11:00:00Z"}}"#
                )
            };
            sparse.push((format!("v1/p/team/{name}.jsonl"), contents.into_bytes()));
        }
        let client = signed_client(&temp.path().join("state"), sparse);
        let matches = search(&client, "TEAM/TOOL").unwrap();
        assert_eq!(matches.omitted, 1);
        assert_eq!(matches.packages.len(), 20);
        let listed = &matches.packages[0];
        let mut search_line = Vec::new();
        listed.write_search(&mut search_line).unwrap();
        let search_line = String::from_utf8(search_line).unwrap();
        assert!(
            search_line.starts_with("team/tool00 1.0.0 [malware] [hook]"),
            "{search_line}"
        );
        let search_row = listed.search_json();
        assert_eq!(search_row["hooks"], true);
        assert_eq!(search_row["mcp"], false);
        assert!(matches.packages[1].cooling);
        let matches = search(&client, "team/").unwrap();
        assert_eq!(matches.omitted, 2);
        assert_eq!(matches.packages.len(), 19);
        assert_eq!(matches.packages[0].file.key.to_string(), "team/tool00");
        assert_eq!(matches.packages[18].file.key.to_string(), "team/tool18");
        let direct = info(&client, "team/alpha").unwrap();
        let short = info(&client, "alpha").unwrap();
        assert_eq!(short[0].file, direct[0].file);
        let values = short[0].info_json();
        assert_eq!(values["owner_id"], 3);
        assert_eq!(values["versions"][0]["description"], "Test\u{1b} package");
        assert_eq!(values["versions"][1]["yank"], "malware");
        let mut human = Vec::new();
        short[0]
            .write_info(&mut human, &Theme::plain(80), false)
            .unwrap();
        let human = String::from_utf8(human).unwrap();
        assert!(human.contains("Test package"));
        assert!(human.starts_with("team/alpha [delisted] [malware]\n"));
        assert!(human.contains("malware found"));
        assert!(human.contains("hook: setup"));
        assert!(!human.contains(['\x1b', '\u{202e}']));
        // The default view has no full commit, numeric IDs or digests.
        assert!(human.contains("Commit: aaaaaaa\n"));
        // The newest resolvable version (1.0.0) shows its declared powers. The yanked
        // 1.1.0 shows its executable line only.
        let statement = concat!(
            "The publisher says it only reads `~/.config/team`, connects to `api.example.com` and runs `git`. ",
            "This is the publisher's ",
            "claim."
        );
        assert_eq!(human.matches(statement).count(), 1);
        assert!(human.contains(&format!("    hook: setup\n      {statement}\n")));
        assert!(!human.contains("Declared entries:"));
        assert!(!human.contains("reads nothing"));
        assert!(!human.contains("Owner ID") && !human.contains("sha256:"));
        let mut verbose = Vec::new();
        short[0]
            .write_info(&mut verbose, &Theme::plain(80), true)
            .unwrap();
        let verbose = String::from_utf8(verbose).unwrap();
        assert!(verbose.contains("Commit: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"));
        assert!(verbose.contains("Owner ID: 3") && verbose.contains("Powers digest: sha256:"));
        assert!(verbose.contains("hook setup"));
        assert_eq!(verbose.matches(statement).count(), 2);
        assert!(verbose.contains(
            "      Declared entries:\n        reads `~/.config/team`\n        connects to `api.example.com`\n        runs `git`\n"
        ));
        let json = short[0].info_json();
        assert_eq!(
            json["versions"][0]["executables"][0]["declared"]["exec"][0],
            "git"
        );
    }
}
