use serde::Deserialize;
use serde_json::{Map, Value};

use super::{
    DeclaredDep, FolderPlugin, MarketplacePlugin, MarketplaceSource, Pin, PluginEntry,
    normalize_local_path, validate_string,
};
use crate::ExitCode;
use crate::git::{Commit, FetchUrl, cache::validate_ref_hint};
use crate::output::diagnostic::Diagnostic;
use crate::source::{SourceError, SourceId, normalize_subdir};

#[derive(Deserialize)]
pub(super) struct RawPlugin {
    name: String,
    version: Option<String>,
    #[serde(default)]
    dependencies: Vec<DeclaredDep>,
    #[serde(default)]
    source: Value,
    #[serde(default)]
    sha: Value,
    #[serde(rename = "ref", default)]
    reference: Value,
}

enum ResolvedSource {
    Git(GitSource),
    Folder(SourceId),
}

struct GitSource {
    identity: SourceId,
    repo: SourceId,
    subdir: Option<String>,
    fetch: FetchUrl,
    is_local: bool,
    pin: Pin,
    ref_hint: Option<String>,
}

impl RawPlugin {
    pub(super) fn resolve(
        self,
        index: usize,
        plugin_root: Option<&str>,
        context: MarketplaceSource<'_>,
    ) -> PluginEntry {
        match self.resolve_source(plugin_root, context) {
            Ok(ResolvedSource::Git(source)) => PluginEntry::Supported(MarketplacePlugin {
                name: self.name,
                version: self.version,
                source: source.identity,
                repo: source.repo,
                subdir: source.subdir,
                fetch: source.fetch,
                is_local: source.is_local,
                pin: source.pin,
                ref_hint: source.ref_hint,
                declared_dependencies: self.dependencies,
            }),
            Ok(ResolvedSource::Folder(source)) => PluginEntry::Folder(FolderPlugin {
                name: self.name,
                source,
                declared_dependencies: self.dependencies,
            }),
            Err(Rejection::Invalid(mut reason)) => {
                reason.headline = format!("invalid marketplace plugin {:?}", self.name);
                reason.causes.insert(
                    0,
                    format!("check plugins[{index}] in the marketplace manifest"),
                );
                PluginEntry::Invalid {
                    index,
                    name: Some(self.name),
                    diagnostic: reason,
                }
            }
            Err(Rejection::RelativePath) => PluginEntry::Unsupported {
                reason: Diagnostic::new(
                    format!("marketplace plugin {:?} uses a relative path", self.name),
                    ExitCode::Failure,
                )
                .cause("a marketplace read from a URL has no repository for relative paths")
                .help("use a public HTTPS Git source for this plugin"),
                name: self.name,
                kind: "relative-path".to_owned(),
            },
            Err(Rejection::Unsupported(kind)) => {
                let headline = format!(
                    "marketplace plugin {:?} uses an unsupported source kind",
                    self.name
                );
                let headline = if kind
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    format!("{headline} {kind:?}")
                } else {
                    headline
                };
                let reason = Diagnostic::new(headline, ExitCode::Failure)
                    .cause(format!(
                        "plugins[{index}].source.source is not a supported Git or local source kind"
                    ))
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
        context: MarketplaceSource<'_>,
    ) -> Result<ResolvedSource, Rejection> {
        if let Some(version) = &self.version {
            bounded("version", version)?;
        }
        for (index, dependency) in self.dependencies.iter().enumerate() {
            let field = format!("dependencies[{index}]");
            match dependency {
                DeclaredDep::Bare(name) => {
                    bounded(&field, name)?;
                }
                DeclaredDep::Qualified {
                    name,
                    marketplace,
                    version,
                } => {
                    bounded(&format!("{field}.name"), name)?;
                    if let Some(marketplace) = marketplace {
                        bounded(&format!("{field}.marketplace"), marketplace)?;
                    }
                    if let Some(version) = version {
                        bounded(&format!("{field}.version"), version)?;
                    }
                }
            }
        }

        match &self.source {
            Value::String(path) => {
                reject_local_pins(!self.sha.is_null() || !self.reference.is_null())?;
                relative_source(path, plugin_root, context)
            }
            Value::Object(object) => match required(object, "source")? {
                "local" => {
                    reject_local_pins(
                        ["sha", "ref"]
                            .into_iter()
                            .any(|key| object.get(key).is_some_and(|value| !value.is_null()))
                            || !self.sha.is_null()
                            || !self.reference.is_null(),
                    )?;
                    relative_source(required(object, "path")?, plugin_root, context)
                }
                "url" => {
                    remote_source(required(object, "url")?, None, object).map(ResolvedSource::Git)
                }
                "git" if matches!(context, MarketplaceSource::Folder { .. }) => {
                    remote_source(required(object, "url")?, None, object).map(ResolvedSource::Git)
                }
                "git-subdir" => remote_source(
                    required(object, "url")?,
                    Some(required(object, "path")?),
                    object,
                )
                .map(ResolvedSource::Git),
                "github" => {
                    let repo = required(object, "repo")?;
                    if !repo.split_once('/').is_some_and(|(owner, name)| {
                        valid_github_segment(owner) && valid_github_segment(name)
                    }) {
                        return Err(invalid(
                            "source.repo must contain a GitHub owner and repository",
                            "set source.repo to a value such as `owner/repository`",
                        ));
                    }
                    remote_source(&format!("https://github.com/{repo}"), None, object)
                        .map(ResolvedSource::Git)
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
    RelativePath,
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

fn reject_local_pins(has_pin: bool) -> Result<(), Rejection> {
    if has_pin {
        return Err(invalid(
            "sha and ref only apply to Git sources",
            "remove sha and ref from this local source",
        ));
    }
    Ok(())
}

fn relative_source(
    path: &str,
    plugin_root: Option<&str>,
    context: MarketplaceSource<'_>,
) -> Result<ResolvedSource, Rejection> {
    if matches!(context, MarketplaceSource::Url { .. }) {
        return Err(Rejection::RelativePath);
    }
    bounded("source path", path)?;
    let first_segment = path.split('/').find(|part| !matches!(*part, "." | ""));
    if path.contains("://") || first_segment.is_some_and(|part| part.contains(':')) {
        return Err(invalid(
            "a relative source path cannot contain a URL scheme or a colon in its first segment",
            "use an explicit Git source object for a Git URL",
        ));
    }
    let subdir = normalize_local_path(path)?.map(|path| match plugin_root {
        Some(root) => format!("{root}/{path}"),
        None => path,
    });
    let (identity, fetch, commit) = match context {
        MarketplaceSource::Folder { identity, .. } => {
            let source = if let Some(subdir) = subdir {
                let folder = identity
                    .as_str()
                    .strip_prefix("path+")
                    .expect("folder identity");
                SourceId::marketplace_path(&format!("{}/{subdir}", folder.trim_end_matches('/')))?
            } else {
                identity.clone()
            };
            return Ok(ResolvedSource::Folder(source));
        }
        MarketplaceSource::Git {
            identity,
            fetch,
            commit,
            ..
        } => (identity, fetch, commit),
        MarketplaceSource::Url { .. } => unreachable!("URL marketplace has no local sources"),
    };
    let source = match subdir.as_deref() {
        Some(subdir) => {
            let repo = identity
                .as_str()
                .strip_prefix("git+")
                .ok_or(SourceError::InvalidGitUrl)?;
            SourceId::parse_git(repo, Some(subdir))?
        }
        None => identity.clone(),
    };
    Ok(ResolvedSource::Git(GitSource {
        identity: source,
        repo: identity.clone(),
        subdir,
        fetch: fetch.clone(),
        is_local: true,
        pin: Pin::Rev(commit.clone()),
        ref_hint: None,
    }))
}

fn valid_github_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with(['-', '.'])
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn remote_source(
    url: &str,
    subdir: Option<&str>,
    object: &Map<String, Value>,
) -> Result<GitSource, Rejection> {
    if url
        .chars()
        .chain(subdir.into_iter().flat_map(str::chars))
        .any(super::invalid_path_character)
    {
        return Err(invalid(
            "source contains a control or Unicode format character",
            "remove the character from the source URL or subdirectory",
        ));
    }
    let fetch = FetchUrl::parse(url)?;
    let subdir = subdir.map(normalize_subdir).transpose()?;
    let repo = SourceId::parse_git(url, None)?;
    let identity = match subdir.as_deref() {
        Some(subdir) => SourceId::parse_git(url, Some(subdir))?,
        None => repo.clone(),
    };
    let sha = optional(object, "sha")?;
    let reference = optional(object, "ref")?;
    let (pin, ref_hint) = match sha {
        Some(sha) => {
            let commit: Commit = sha.parse().map_err(|_| {
                invalid(
                    "source.sha must contain exactly 40 hexadecimal digits",
                    "set source.sha to a full Git commit ID or omit it",
                )
            })?;
            let commit = match reference {
                Some(reference) => commit.with_ref_hint(reference).map_err(|_| invalid_ref())?,
                None => commit,
            };
            (Pin::Rev(commit), reference.map(str::to_owned))
        }
        None => (
            reference.map(ref_pin).transpose()?.unwrap_or(Pin::None),
            None,
        ),
    };
    Ok(GitSource {
        identity,
        repo,
        subdir,
        fetch,
        is_local: false,
        pin,
        ref_hint,
    })
}

fn ref_pin(reference: &str) -> Result<Pin, Rejection> {
    validate_ref_hint(reference).map_err(|_| invalid_ref())?;
    let (name, pin): (_, fn(String) -> Pin) =
        if let Some(branch) = reference.strip_prefix("refs/heads/") {
            (branch, Pin::Branch)
        } else if let Some(tag) = reference.strip_prefix("refs/tags/") {
            (tag, Pin::Tag)
        } else {
            (reference, Pin::Ref)
        };
    Ok(pin(name.to_owned()))
}

fn invalid_ref() -> Rejection {
    invalid(
        "source.ref must be a valid Git branch, tag, or ref",
        "set source.ref to a valid Git ref or omit it",
    )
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
