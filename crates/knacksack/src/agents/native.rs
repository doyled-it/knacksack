use std::path::PathBuf;

use serde::Deserialize;

use crate::{git::FetchUrl, https_marketplace::MarketplaceUrl, source::SourceId};

use super::{AdapterError, Agent, Diagnostic};

/// Native installs and warnings that leave the inventory usable.
#[derive(Debug, Default)]
pub struct Native {
    /// Installs keyed by plugin key, scope and project.
    pub plugins: Vec<NativePlugin>,
    /// Ownership marker read failures for the caller to render.
    pub warnings: Vec<Diagnostic>,
}

impl Native {
    pub(super) fn warn_marker(&mut self, agent: Agent, error: AdapterError) {
        self.warnings.push(
            Diagnostic::warning(format!(
                "could not read a {} ownership marker",
                agent.display_name()
            ))
            .cause(error.to_string())
            .help("run `ks doctor -v` to inspect agent state"),
        );
    }

    pub(super) fn require(&self, plugin: &NativePlugin) -> Result<(), AdapterError> {
        if !plugin.key.starts_with('-')
            && self
                .plugins
                .iter()
                .any(|row| row.identity() == plugin.identity())
        {
            Ok(())
        } else {
            Err(AdapterError::Conflict {
                message: format!(
                    "{} is no longer a native plugin in the selected scope",
                    plugin.key
                ),
            })
        }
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
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "lowercase")]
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
    /// Agent-managed installed directory.
    pub install_path: Option<PathBuf>,
    /// Source directory reported by the agent, when distinct from the install path.
    pub read_from_folder: Option<PathBuf>,
    /// Installed Git commit when the agent records it.
    pub commit: Option<String>,
    /// Repository-relative declaration recorded by Claude Code.
    pub subdir: Option<String>,
    /// Canonical source when the agent includes it in the inventory.
    pub marketplace_source: Option<NativeSource>,
}

impl NativePlugin {
    pub(super) fn identity(&self) -> (&str, NativeScope, Option<&std::path::Path>) {
        (&self.key, self.scope, self.project.as_deref())
    }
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
