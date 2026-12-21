use std::collections::BTreeSet;

use knacksack_index::code::{CodeFindings, Finding, Reason};
use knacksack_index::manifest::Powers;

use crate::scan::{declares_program, write_allowed};

pub(crate) fn flags_from_findings(
    part_id: &str,
    declared: &Powers,
    findings: &CodeFindings,
    flags: &mut BTreeSet<String>,
) {
    flags.extend(
        findings
            .hosts
            .iter()
            .chain(&findings.files.remote)
            .filter(|item| !declares_host(&item.name, &declared.net))
            .map(|item| evidence("network", item)),
    );
    flags.extend(
        findings
            .writes
            .iter()
            .filter(|item| !write_is_declared(&item.name, &declared.fs.write))
            .map(|item| evidence("fs-write", item)),
    );
    flags.extend(
        findings
            .env
            .iter()
            .filter(|item| secret_name(&item.name) || declared.env.is_empty())
            .map(|item| evidence("env", item)),
    );
    flags.extend(
        findings
            .programs
            .iter()
            .filter(|item| !declares_program(&item.name, &declared.exec))
            .map(|item| evidence("exec", item)),
    );
    flags.extend(findings.reads.iter().map(|item| evidence("fs-read", item)));
    for item in &findings.unfollowed {
        let code = match item.reason {
            Reason::ReadsWholeEnvironment => "env",
            Reason::RunsCodeBuiltAtRunTime
            | Reason::RunsThroughAWrapper
            | Reason::CommandBuiltAtRunTime
            | Reason::DownloadsAndRuns => "exec",
            _ => continue,
        };
        flags.insert(format!("{code}: {}:{}", item.file, item.line));
    }
    if !findings.unfollowed.is_empty() || findings.files.package_limit_reached {
        flags.insert(format!("unfollowed: {part_id}"));
    }
}

fn evidence(code: &str, item: &Finding) -> String {
    format!("{code}: {}:{}", item.file, item.line)
}

fn declares_host(host: &str, declared: &[String]) -> bool {
    if matches!(
        host,
        "(host given at run time)" | "(listens for connections)"
    ) {
        return !declared.is_empty();
    }
    declared.iter().any(|entry| {
        let authority = entry
            .split_once("://")
            .map_or(entry.as_str(), |(_, rest)| rest)
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        let authority = authority.rsplit('@').next().unwrap_or_default();
        let allowed = if authority.starts_with('[') {
            authority
                .find(']')
                .map_or(authority, |end| &authority[..=end])
        } else {
            authority.split(':').next().unwrap_or_default()
        };
        allowed.eq_ignore_ascii_case(host)
    })
}

fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["TOKEN", "SECRET", "KEY", "PASSWORD", "CREDENTIAL", "AWS_"]
        .iter()
        .any(|part| name.contains(part))
}

pub(crate) fn write_is_declared(path: &str, declared: &[String]) -> bool {
    let data = ["$CLAUDE_PLUGIN_DATA", "${CLAUDE_PLUGIN_DATA}"];
    if let Some(path) = strip_root(path, &data) {
        let allowed: Vec<_> = declared
            .iter()
            .filter_map(|entry| strip_root(entry, &data))
            .map(|suffix| {
                if suffix.is_empty() {
                    "/".into()
                } else {
                    suffix.to_owned()
                }
            })
            .collect();
        return write_allowed(if path.is_empty() { "/" } else { path }, &allowed);
    }
    let project = ["$CLAUDE_PROJECT_DIR", "${CLAUDE_PROJECT_DIR}"];
    if let Some(path) = strip_root(path, &project) {
        return write_allowed(path.trim_start_matches(['/', '\\']), declared);
    }
    write_allowed(path, declared)
}

fn strip_root<'a>(path: &'a str, roots: &[&str]) -> Option<&'a str> {
    roots
        .iter()
        .filter_map(|root| path.strip_prefix(root))
        .find(|suffix| suffix.is_empty() || suffix.starts_with(['/', '\\']))
}
