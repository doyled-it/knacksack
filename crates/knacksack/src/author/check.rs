use std::{collections::BTreeMap, fs, path::Path};

use crate::{
    ExitCode,
    manifest::{self, Agent, Manifest, Package, Powers},
    output::diagnostic::Diagnostic,
};

use super::{
    Generation, Kind, build, claude, codex, detect::detect_kind, optional, read_object, read_skill,
    relative_error, scan_components,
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
    let kind = detect_kind(root, marketplace).map_err(|error| {
        problem("cannot detect an authoring folder")
            .cause(relative_error(root, &error))
            .help("run ks new --skill, ks new --plugin, or ks new --marketplace to create one")
    })?;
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
                .cause(relative_error(root, &error))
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
        Err(error) => findings.problems.push(
            problem("cannot read plugin components")
                .cause(relative_error(root, &error))
                .help("repair the indicated plugin component and run ks check again"),
        ),
    }
    for path in [claude::PLUGIN_FILE, codex::PLUGIN_FILE] {
        check_plugin_metadata(root, path, manifest.package.as_ref(), findings);
    }

    let package_targets = manifest
        .package
        .as_ref()
        .and_then(|package| package.agents.as_ref());
    let codex = package_targets
        .into_iter()
        .chain(manifest.agents.as_ref())
        .all(|agents| agents.contains(&Agent::Codex));
    if codex && root.join("agents").is_dir() {
        findings.warnings.push(
            Diagnostic::warning("agents are ignored on Codex")
                .cause("the plugin contains an agents/ directory")
                .help("set agents = [\"claude\"] under [package] in ks.toml"),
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
                Diagnostic::warning(format!("Powers for {component} `{name}` are undeclared. It is treated as able to read and write anything."))
                    .help(format!("add `[{section}.{table}]` in ks.toml with fs, net, env, and exec permissions")),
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

fn check_plugin_metadata(
    root: &Path,
    path: &str,
    package: Option<&Package>,
    findings: &mut Findings,
) {
    let file = root.join(path);
    let fix = "edit the file or run ks marketplace build from the marketplace root";
    match read_object(&file) {
        Ok(Some(document)) => {
            let name = package.map(|package| package.name.as_str());
            let version = package.map(|package| package.version.to_string());
            for (key, expected) in [("name", name), ("version", version.as_deref())] {
                let value = document
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.trim().is_empty());
                match (value, expected) {
                    (Some(actual), Some(expected)) if actual != expected => findings.problems.push(
                        problem(format!("plugin metadata in `{path}` differs from ks.toml"))
                            .cause(format!("`{key}` is `{actual}`, expected `{expected}`"))
                            .help(fix),
                    ),
                    (None, _) => findings.problems.push(
                        problem(format!("invalid plugin metadata in `{path}`"))
                            .cause(format!("expected a non-empty string at `{key}`"))
                            .help(fix),
                    ),
                    _ => {}
                }
            }
        }
        Ok(None) if file.parent().is_some_and(Path::is_dir) => findings.problems.push(
            problem(format!("missing plugin metadata `{path}`"))
                .help("create the file with the package name and version, or run ks marketplace build from the marketplace root"),
        ),
        Ok(None) => {}
        Err(error) => findings.problems.push(
            problem(format!("invalid plugin metadata in `{path}`"))
                .cause(relative_error(root, &error))
                .help(fix),
        ),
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
        Err(error) => findings.problems.push(error),
    }
}

fn problem(headline: impl Into<String>) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}
