use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crate::{git::FetchUrl, https_marketplace::MarketplaceUrl, source::SourceId};

use super::{AdapterError, Agent, Diagnostic, ScopeId};

/// Native installs and warnings that leave the inventory usable.
#[derive(Debug, Default)]
pub struct Native {
    /// Installs keyed by plugin key, scope and project.
    pub plugins: Vec<NativePlugin>,
    /// Inventory and ownership marker warnings for the caller to render.
    pub warnings: Vec<Diagnostic>,
    /// Remote catalogs excluded from this inventory.
    pub remote_catalogs: BTreeSet<String>,
}

impl Native {
    pub(crate) fn remote_catalog_note(&self) -> Option<String> {
        (!self.remote_catalogs.is_empty()).then(|| {
            let names = self
                .remote_catalogs
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            format!("Codex remote catalog plugins are not checked: {names}.")
        })
    }

    pub(super) fn warn_marker(&mut self, agent: Agent, error: AdapterError) {
        self.warnings.push(
            Diagnostic::warning(format!(
                "could not read a {} ownership marker",
                agent.display_name()
            ))
            .cause(error.to_string()),
        );
    }

    pub(super) fn require(&self, plugin: &NativePlugin) -> Result<&NativePlugin, AdapterError> {
        let matching = self.plugins.iter().find(|row| {
            !plugin.key.starts_with('-')
                && row.key == plugin.key
                && row.scope == plugin.scope
                && same_project(row.project.as_deref(), plugin.project.as_deref())
        });
        let row = matching.ok_or_else(|| AdapterError::Conflict {
            message: format!(
                "{} is no longer a native plugin in the selected scope",
                plugin.key
            ),
        })?;
        if row.name != plugin.name
            || row.marketplace != plugin.marketplace
            || row.version != plugin.version
            || row.commit != plugin.commit
            || row.subdir != plugin.subdir
            || row.install_path != plugin.install_path
            || row.read_from_folder != plugin.read_from_folder
        {
            return Err(AdapterError::Conflict {
                message: format!("the native installation changed for {}", plugin.key),
            });
        }
        Ok(row)
    }
}

pub(super) fn redact_command_error(error: AdapterError) -> AdapterError {
    match error {
        AdapterError::Command { command, message } => AdapterError::Command {
            command: crate::git::process::redact_stderr(&command),
            message: crate::git::process::redact_stderr(&message),
        },
        error => error,
    }
}

/// The agent setting to which a native installation belongs.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum NativeScope {
    /// User-wide installation.
    #[default]
    User,
    /// Installation shared by a project.
    Project,
    /// Local installation in one project.
    Local,
}

impl NativeScope {
    /// Scope as spelled in the agent command.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Project => "project",
            Self::Local => "local",
        }
    }
}

/// A plugin discovered through the agent's native installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativePlugin {
    /// Agent-specific identity.
    pub key: String,
    /// Plugin name.
    pub name: String,
    /// Native marketplace name.
    pub marketplace: String,
    /// Installation scope.
    pub scope: NativeScope,
    /// Project root for a project or local installation.
    pub project: Option<PathBuf>,
    /// Reported native version, when available.
    pub version: Option<String>,
    /// Whether the agent reports this install enabled.
    pub enabled: bool,
    /// Agent-managed installed directory, when the inventory reports it.
    pub install_path: Option<PathBuf>,
    /// Claude Code's `readFromFolder` source directory for adopt's local-edit check.
    pub read_from_folder: Option<PathBuf>,
    /// Installed Git commit when the agent records it.
    pub commit: Option<String>,
    /// Repository-relative declaration recorded by Claude Code.
    pub subdir: Option<String>,
    /// Canonical source when the agent includes it in the inventory.
    pub marketplace_source: Option<NativeSource>,
}

impl NativePlugin {
    pub(crate) fn reported_version(&self) -> Option<&str> {
        self.version.as_deref().filter(|version| {
            !version.is_empty() && *version != "local" && self.cache_revision().is_none()
        })
    }

    pub(crate) fn reported_revision(&self) -> Option<&str> {
        self.commit.as_deref().or_else(|| self.cache_revision())
    }

    fn cache_revision(&self) -> Option<&str> {
        let (revision, suffix) = self.version.as_deref()?.split_once('-')?;
        (revision.len() == 12
            && suffix.len() == 8
            && revision
                .bytes()
                .chain(suffix.bytes())
                .all(|byte| byte.is_ascii_hexdigit()))
        .then_some(revision)
    }

    pub(crate) fn installed_version_label(&self) -> String {
        version_label(
            "installed",
            self.reported_version(),
            self.reported_revision(),
        )
    }
}

pub(crate) fn version_label(side: &str, version: Option<&str>, revision: Option<&str>) -> String {
    match (version, revision.map(short_revision)) {
        (Some(version), Some(revision)) => {
            format!("{side} version {version} (revision {revision})")
        }
        (Some(version), None) => format!("{side} version {version}"),
        (None, Some(revision)) => format!("{side} revision {revision}"),
        (None, None) => format!("{side} version unknown"),
    }
}

pub(crate) fn short_revision(revision: &str) -> &str {
    revision.get(..7).unwrap_or(revision)
}

pub(super) fn canonical_project(path: &Path) -> PathBuf {
    if path.is_absolute()
        && let Ok(scope) = ScopeId::project(path)
        && let Some(root) = scope.root()
    {
        return root.to_owned();
    }
    path.to_owned()
}

pub(crate) fn same_project(left: Option<&Path>, right: Option<&Path>) -> bool {
    left == right || left.map(canonical_project) == right.map(canonical_project)
}

/// Marketplace location associated with a native installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NativeSource {
    /// A Git marketplace repository.
    Git {
        /// Canonical, credential-free Git URL.
        url: String,
        /// Optional marketplace Git ref.
        ref_: Option<String>,
        /// Repository-relative plugin directory.
        subdir: Option<String>,
    },
    /// An HTTPS marketplace manifest.
    Https {
        /// Canonical manifest URL.
        url: String,
    },
    /// A local marketplace directory or manifest file.
    Local {
        /// Marketplace path.
        path: PathBuf,
    },
    /// The source is absent, unsupported or unusable.
    Unknown {
        /// Reason suitable for displaying without the raw source.
        why: String,
    },
}

impl NativeSource {
    pub(super) fn unknown(why: &str) -> Self {
        Self::Unknown { why: why.into() }
    }

    pub(super) fn git(address: &str, ref_: Option<String>, subdir: Option<&str>) -> Self {
        if has_credentials(address) {
            return Self::unknown("the marketplace address contains credentials");
        }
        let Some(source) = FetchUrl::parse(address)
            .ok()
            .and_then(|_| SourceId::parse_git(address, subdir).ok())
        else {
            return Self::unknown("the marketplace has an invalid Git source");
        };
        let repo = source.repo();
        let Some(url) = repo.as_str().strip_prefix("git+") else {
            return Self::unknown("the marketplace has an invalid Git source");
        };
        Self::Git {
            url: url.into(),
            ref_,
            subdir: source.subdir().map(str::to_owned),
        }
    }

    pub(super) fn https(address: &str) -> Self {
        if has_credentials(address) {
            return Self::unknown("the marketplace address contains credentials");
        }
        match MarketplaceUrl::parse(address) {
            Ok(url) => Self::Https {
                url: url.key().into(),
            },
            Err(_) => Self::unknown("the marketplace has an invalid HTTPS source"),
        }
    }
}

fn has_credentials(address: &str) -> bool {
    address.contains('?')
        || address.split_once("://").is_some_and(|(scheme, rest)| {
            let authority = rest.split(['/', '#']).next().unwrap_or_default();
            authority.rsplit_once('@').is_some_and(|(userinfo, _)| {
                !scheme.eq_ignore_ascii_case("ssh") || userinfo.contains(':')
            })
        })
}

#[cfg(test)]
pub(crate) fn fixture_plugin(name: &str) -> NativePlugin {
    NativePlugin {
        key: format!("{name}@native"),
        name: name.into(),
        marketplace: "native".into(),
        scope: NativeScope::User,
        project: None,
        version: None,
        enabled: true,
        install_path: None,
        read_from_folder: None,
        commit: None,
        subdir: None,
        marketplace_source: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rehearsal_native_versions_distinguish_cache_revisions_and_versions() {
        let mut plugin = fixture_plugin("demo");
        for (version, commit, cache, reported_version, reported_revision, label) in [
            (None, None, None, None, None, "installed version unknown"),
            (
                Some("local"),
                None,
                None,
                None,
                None,
                "installed version unknown",
            ),
            (
                Some("03ee161f621d-c616a5e9"),
                None,
                Some("03ee161f621d"),
                None,
                Some("03ee161f621d"),
                "installed revision 03ee161",
            ),
            (
                Some("03ee161f621d-z616a5e9"),
                None,
                None,
                Some("03ee161f621d-z616a5e9"),
                None,
                "installed version 03ee161f621d-z616a5e9",
            ),
            (
                Some("03ee161f621d-c616a5e9"),
                Some("abcdef01234"),
                Some("03ee161f621d"),
                None,
                Some("abcdef01234"),
                "installed revision abcdef0",
            ),
            (
                Some("1.4.0-rc.1"),
                Some("abcdef01234"),
                None,
                Some("1.4.0-rc.1"),
                Some("abcdef01234"),
                "installed version 1.4.0-rc.1 (revision abcdef0)",
            ),
        ] {
            plugin.version = version.map(str::to_owned);
            plugin.commit = commit.map(str::to_owned);
            assert_eq!(plugin.cache_revision(), cache);
            assert_eq!(plugin.reported_version(), reported_version);
            assert_eq!(plugin.reported_revision(), reported_revision);
            assert_eq!(plugin.installed_version_label(), label);
        }
    }
}
