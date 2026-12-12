use std::{env, path::PathBuf};

use crate::{
    ExitCode,
    manifest::{MarketplacePlugin, Package, normalize_plugin_path},
    output::diagnostic::Diagnostic,
};

use super::{Kind, build, detect::detect_kind, relative_error};

pub(crate) struct Selection {
    pub root: PathBuf,
    pub kind: Kind,
    pub package: Package,
}

pub(crate) fn select(plugin: Option<&str>) -> Result<Selection, Diagnostic> {
    let cwd = env::current_dir()
        .map_err(|error| failure("cannot open the current directory").cause(error.to_string()))?;
    let manifest = build::load_manifest(&cwd, &cwd.join("ks.toml"))?;
    if let Some(marketplace) = manifest.marketplace {
        if let Some(name) = plugin
            && marketplace.plugin.iter().any(
                |entry| matches!(entry, MarketplacePlugin::Remote(remote) if remote.name == name),
            )
        {
            return Err(
                failure(format!("remote plugin `{name}` cannot be selected"))
                    .cause("the marketplace only lists a Git source for this plugin")
                    .help(
                        "run the command from the plugin's own repository or select a local plugin",
                    ),
            );
        }
        let mut listed = Vec::new();
        for entry in &marketplace.plugin {
            let MarketplacePlugin::Local { path } = entry else {
                continue;
            };
            let path = normalize_plugin_path(path).map_err(Diagnostic::from)?;
            let package = build::load_plugin(&cwd, &path)?
                .package
                .expect("listed plugin has a package");
            listed.push((path, package));
        }
        let available = if listed.is_empty() {
            "this marketplace lists no local plugins".into()
        } else {
            let mut names: Vec<_> = listed
                .iter()
                .map(|(_, package)| package.name.as_str())
                .collect();
            names.sort_unstable();
            format!("listed plugins: {}", names.join(", "))
        };
        let name = plugin.ok_or_else(|| {
            failure("a marketplace requires --plugin <name>")
                .cause(&available)
                .help("choose a listed plugin with --plugin <name>")
        })?;
        let mut matches = listed
            .into_iter()
            .filter(|(_, package)| package.name == name);
        let (path, package) = matches.next().ok_or_else(|| {
            failure(format!("no listed plugin named `{name}`"))
                .cause(available)
                .help("choose a listed plugin with --plugin <name>")
        })?;
        if matches.next().is_some() {
            return Err(failure(format!("multiple listed plugins named `{name}`"))
                .help("give the listed plugins distinct package names"));
        }
        return Ok(Selection {
            root: cwd.join(path),
            kind: Kind::Plugin,
            package,
        });
    }
    if plugin.is_some() {
        return Err(failure("--plugin requires a marketplace root")
            .help("run the command from the package folder without --plugin"));
    }
    let package = manifest.package.ok_or_else(|| {
        failure("ks.toml has no [package] table")
            .help("run the command from a skill or plugin folder")
    })?;
    let kind = detect_kind(&cwd, false).map_err(|error| {
        failure("cannot detect the package kind")
            .cause(relative_error(&cwd, &error))
            .help("run the command from a skill or plugin folder")
    })?;
    Ok(Selection {
        root: cwd,
        kind,
        package,
    })
}

fn failure(headline: impl Into<String>) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}
