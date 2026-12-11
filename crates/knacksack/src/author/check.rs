use std::{collections::BTreeMap, fs, path::Path};

use crate::{
    ExitCode,
    manifest::{self, Agent, Manifest, Powers},
    output::diagnostic::Diagnostic,
};

use super::{
    Generation, Kind, build, claude, codex, detect::detect_kind, optional, read_object, read_skill,
    scan_components,
};

#[derive(Default)]
pub(crate) struct Findings {
    pub(crate) problems: Vec<Diagnostic>,
    pub(crate) warnings: Vec<Diagnostic>,
}

pub(crate) fn inspect(root: &Path, findings: &mut Findings) -> Result<Kind, Diagnostic> {
    let text = optional(fs::read_to_string(root.join("ks.toml"))).map_err(|error| {
        problem("cannot read ks.toml")
            .cause(error.to_string())
            .help("run ks check from the package or marketplace folder")
    })?;
    let manifest = text
        .as_deref()
        .map(manifest::parse)
        .transpose()
        .map_err(Diagnostic::from)?;
    let marketplace = manifest
        .as_ref()
        .is_some_and(|manifest| manifest.marketplace.is_some());
    let kind = detect_kind(root, marketplace)
        .map_err(|error| problem("cannot detect an authoring folder").cause(error.to_string()))?;
    let manifest = manifest.ok_or_else(|| {
        problem("cannot read ks.toml")
            .cause("the current folder has no ks.toml manifest")
            .help("add ks.toml to this folder")
    })?;
    match kind {
        Kind::Skill => {
            let expected = root.file_name().unwrap_or_default().to_string_lossy();
            check_skill(root, "SKILL.md", &expected, findings);
            check_powers("hooks", &manifest.hooks, &[], findings);
            check_powers("mcp", &manifest.mcp, &[], findings);
        }
        Kind::Plugin => check_plugin(root, &manifest, findings),
        Kind::Marketplace => check_marketplace(root, findings),
    }
    Ok(kind)
}

fn check_skill(root: &Path, path: &str, expected: &str, findings: &mut Findings) {
    match read_skill(&root.join(path)) {
        Ok(skill) if skill.name == expected => {}
        Ok(skill) => findings.problems.push(
            problem(format!("skill name does not match its folder in `{path}`"))
                .cause(format!("found `{}`, expected `{expected}`", skill.name))
                .help(format!("set the frontmatter name to `{expected}`")),
        ),
        Err(error) => findings.problems.push(
            problem(format!("invalid skill metadata in `{path}`"))
                .cause(error.to_string())
                .help("set a single-line name and description in SKILL.md frontmatter"),
        ),
    }
}

fn check_plugin(root: &Path, manifest: &Manifest, findings: &mut Findings) {
    match scan_components(root) {
        Ok(components) => {
            for name in &components.skills {
                check_skill(root, &format!("skills/{name}/SKILL.md"), name, findings);
            }
            check_powers("hooks", &manifest.hooks, &components.hooks, findings);
            check_powers("mcp", &manifest.mcp, &components.mcp_servers, findings);
        }
        Err(error) => findings
            .problems
            .push(problem("cannot read plugin components").cause(error.to_string())),
    }
    for path in [claude::PLUGIN_FILE, codex::PLUGIN_FILE] {
        check_plugin_metadata(root, path, findings);
    }

    let targets = manifest
        .package
        .as_ref()
        .and_then(|package| package.agents.as_ref());
    let codex = targets.map_or_else(
        || root.join(codex::PLUGIN_DIR).is_dir(),
        |agents| agents.contains(&Agent::Codex),
    );
    if codex && root.join("agents").is_dir() {
        findings.warnings.push(
            Diagnostic::warning("agents are ignored on Codex")
                .cause("the plugin contains an agents/ directory")
                .help("set `[package].agents` to narrow the plugin's targets"),
        );
    }
}

fn check_powers(
    section: &str,
    declarations: &BTreeMap<String, Powers>,
    detected: &[String],
    findings: &mut Findings,
) {
    let component = if section == "hooks" {
        "hook"
    } else {
        "MCP server"
    };
    for name in detected {
        if !declarations.contains_key(name) {
            let table = toml_edit::Key::new(name);
            findings.warnings.push(
                Diagnostic::warning(format!("{component} `{name}` powers undeclared, summarised as can read and write anything"))
                    .help(format!("declare its powers in `[{section}.{table}]` in ks.toml")),
            );
        }
    }
    for name in declarations.keys() {
        if detected.binary_search(name).is_err() {
            let table = toml_edit::Key::new(name);
            findings.problems.push(
                problem(format!(
                    "powers table `[{section}.{table}]` has no matching {component}"
                ))
                .help("remove the table or correct the component name"),
            );
        }
    }
}

fn check_plugin_metadata(root: &Path, path: &str, findings: &mut Findings) {
    let file = root.join(path);
    match read_object(&file) {
        Ok(Some(document)) => {
            for key in ["name", "version"] {
                if !document
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
                {
                    findings.problems.push(
                        problem(format!("invalid plugin metadata in `{path}`"))
                            .cause(format!("expected a non-empty string at `{key}`")),
                    );
                }
            }
        }
        Ok(None) if file.parent().is_some_and(Path::is_dir) => findings
            .problems
            .push(problem(format!("missing plugin metadata `{path}`"))),
        Ok(None) => {}
        Err(error) => findings
            .problems
            .push(problem(format!("invalid plugin metadata in `{path}`")).cause(error.to_string())),
    }
}

fn check_marketplace(root: &Path, findings: &mut Findings) {
    match build::prepare(root) {
        Ok(files) => {
            let stale: Vec<_> = files
                .iter()
                .filter(|file| file.generation() == Generation::Written)
                .map(|file| build::relative_path(root, file.path()))
                .collect();
            if !stale.is_empty() {
                findings.problems.push(build::stale_diagnostic(&stale));
            }
        }
        Err(error) => findings
            .problems
            .push(error.help("run ks marketplace build")),
    }
}

fn problem(headline: impl Into<String>) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}
