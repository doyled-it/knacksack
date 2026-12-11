use serde::Deserialize;
use serde_json::{Map, Value};

use super::{DeclaredDep, MarketplacePlugin, Pin, PluginEntry, validate_string};
use crate::ExitCode;
use crate::git::{Commit, FetchUrl};
use crate::output::diagnostic::Diagnostic;
use crate::source::{SourceError, SourceId, normalize_subdir};

#[derive(Deserialize)]
pub(super) struct RawPlugin {
    pub(super) name: String,
    version: Option<String>,
    #[serde(default)]
    dependencies: Vec<DeclaredDep>,
    #[serde(default)]
    source: Value,
}

impl RawPlugin {
    pub(super) fn resolve(
        self,
        field: &str,
        plugin_root: Option<&str>,
        identity: &SourceId,
        fetch: &FetchUrl,
        commit: &Commit,
    ) -> PluginEntry {
        match self.resolve_source(plugin_root, identity, fetch, commit) {
            Ok((source, fetch, pin)) => PluginEntry::Supported(MarketplacePlugin {
                name: self.name,
                version: self.version,
                source,
                fetch,
                pin,
                declared_dependencies: self.dependencies,
            }),
            Err(Rejection::Invalid(mut reason)) => {
                reason.headline = format!("invalid marketplace plugin {:?}", self.name);
                reason
                    .causes
                    .insert(0, format!("check {field} in the marketplace manifest"));
                PluginEntry::Invalid {
                    name: self.name,
                    reason,
                }
            }
            Err(Rejection::Unsupported(kind)) => {
                let reason = Diagnostic::new(
                    format!(
                        "marketplace plugin {:?} uses unsupported source kind {kind:?}",
                        self.name
                    ),
                    ExitCode::Failure,
                )
                .help("use a relative path or a supported Git source for this plugin");
                PluginEntry::Unsupported {
                    name: self.name,
                    kind,
                    reason,
                }
            }
        }
    }

    fn resolve_source(
        &self,
        plugin_root: Option<&str>,
        identity: &SourceId,
        fetch: &FetchUrl,
        commit: &Commit,
    ) -> Result<(SourceId, FetchUrl, Pin), Rejection> {
        if let Some(version) = &self.version {
            bounded("version", version)?;
        }
        for (index, dependency) in self.dependencies.iter().enumerate() {
            let field = format!("dependencies[{index}]");
            match dependency {
                DeclaredDep::Bare(name) => {
                    bounded(&field, name)?;
                }
                DeclaredDep::Qualified { name, marketplace } => {
                    bounded(&format!("{field}.name"), name)?;
                    bounded(&format!("{field}.marketplace"), marketplace)?;
                }
            }
        }

        match &self.source {
            Value::String(path) => relative_source(path, plugin_root, identity, fetch, commit),
            Value::Object(object) => match required(object, "source")? {
                "local" => relative_source(
                    required(object, "path")?,
                    plugin_root,
                    identity,
                    fetch,
                    commit,
                ),
                "url" => remote_source(required(object, "url")?, None, object),
                "git-subdir" => remote_source(
                    required(object, "url")?,
                    Some(required(object, "path")?),
                    object,
                ),
                "github" => {
                    let repo = required(object, "repo")?;
                    if !repo.split_once('/').is_some_and(|(owner, name)| {
                        !owner.is_empty() && !name.is_empty() && !name.contains('/')
                    }) {
                        return Err(invalid(
                            "source.repo must contain a GitHub owner and repository",
                            "set source.repo to a value such as `owner/repository`",
                        ));
                    }
                    remote_source(&format!("https://github.com/{repo}"), None, object)
                }
                kind => Err(Rejection::Unsupported(kind.to_owned())),
            },
            _ => Err(invalid(
                "source must be a relative path or an object",
                "set source to a relative path or a supported Git source",
            )),
        }
    }
}

enum Rejection {
    Invalid(Diagnostic),
    Unsupported(String),
}

impl From<SourceError> for Rejection {
    fn from(error: SourceError) -> Self {
        Self::Invalid(error.into())
    }
}

fn invalid(cause: impl Into<String>, help: &str) -> Rejection {
    Rejection::Invalid(
        Diagnostic::new("invalid marketplace plugin", ExitCode::Failure)
            .cause(cause)
            .help(help),
    )
}

fn relative_source(
    path: &str,
    plugin_root: Option<&str>,
    identity: &SourceId,
    fetch: &FetchUrl,
    commit: &Commit,
) -> Result<(SourceId, FetchUrl, Pin), Rejection> {
    bounded("source path", path)?;
    let path = normalize_subdir(path)?;
    let subdir = match plugin_root {
        Some(root) => format!("{root}/{path}"),
        None => path,
    };
    let repo = identity
        .as_str()
        .strip_prefix("git+")
        .ok_or(SourceError::InvalidGitUrl)?;
    let source = SourceId::parse_git(repo, Some(&subdir))?;
    Ok((source, fetch.clone(), Pin::Rev(commit.clone())))
}

fn remote_source(
    url: &str,
    subdir: Option<&str>,
    object: &Map<String, Value>,
) -> Result<(SourceId, FetchUrl, Pin), Rejection> {
    let fetch = FetchUrl::parse(url)?;
    let source = SourceId::parse_git(url, subdir)?;
    let sha = optional(object, "sha")?;
    let reference = optional(object, "ref")?;
    let pin = match (sha, reference) {
        (Some(sha), _) => Pin::Rev(sha.parse().map_err(|_| {
            invalid(
                "source.sha must contain exactly 40 hexadecimal digits",
                "set source.sha to a full Git commit ID or omit it",
            )
        })?),
        (None, Some(reference)) => {
            if let Some(branch) = reference.strip_prefix("refs/heads/") {
                Pin::Branch(branch.to_owned())
            } else if let Some(tag) = reference.strip_prefix("refs/tags/") {
                Pin::Tag(tag.to_owned())
            } else {
                Pin::Ref(reference.to_owned())
            }
        }
        (None, None) => Pin::None,
    };
    Ok((source, fetch, pin))
}

fn bounded<'a>(field: &str, value: &'a str) -> Result<&'a str, Rejection> {
    validate_string(field, value)
        .map_err(|cause| invalid(cause, "shorten this value in the marketplace manifest"))?;
    Ok(value)
}

fn required<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, Rejection> {
    optional(object, key)?.ok_or_else(|| {
        invalid(
            format!("source.{key} is required"),
            "provide this field in the marketplace manifest",
        )
    })
}

fn optional<'a>(object: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Rejection> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => bounded(&format!("source.{key}"), text).map(Some),
        Some(_) => Err(invalid(
            format!("source.{key} must be a string"),
            "correct this field in the marketplace manifest",
        )),
    }
}
