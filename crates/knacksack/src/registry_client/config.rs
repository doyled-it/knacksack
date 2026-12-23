use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fmt,
    fs::File,
    io::{self, Read},
    path::PathBuf,
};

use ed25519_dalek::VerifyingKey;
use serde::Deserialize;

use crate::{
    ExitCode,
    output::diagnostic::Diagnostic,
    registry::decode_public_key,
    scope::{ScopeEnv, global_dir},
};

use super::{
    pinned,
    transport::{TransportError, parse_url},
};

const PLACEHOLDER: &[u8] = b"https://registry.invalid/not-configured";
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
pub(super) const OIDC_AUDIENCE_ENV: &str = "KNACKSACK_REGISTRY_OIDC_AUDIENCE";

pub(super) struct Pins<'a> {
    pub url: &'a str,
    pub root_keys: &'a [(&'a str, &'a str)],
    pub oidc_audience: &'a str,
    pub oauth_client_id: Option<&'a str>,
}

impl Pins<'_> {
    pub(super) const fn is_placeholder(&self) -> bool {
        matches!(self.url.as_bytes(), PLACEHOLDER) && self.root_keys.is_empty()
    }
}

pub(super) const BUILT_IN: Pins<'static> = Pins {
    url: pinned::URL,
    root_keys: pinned::ROOT_KEYS,
    oidc_audience: pinned::OIDC_AUDIENCE,
    oauth_client_id: pinned::OAUTH_CLIENT_ID,
};

#[derive(Default)]
pub(super) struct RegistryOverrides<'a> {
    pub url: Option<&'a str>,
    pub root_keys: Option<&'a str>,
    pub oidc_audience: Option<&'a str>,
    pub oauth_client_id: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub struct RegistryConfig {
    url: String,
    host: String,
    roots: BTreeMap<String, VerifyingKey>,
    path: PathBuf,
    pub oidc_audience: Option<String>,
    pub oauth_client_id: Option<String>,
    pub cooling_days: u32,
    url_overridden_without_roots: Option<UrlOverride>,
    empty_env_roots: bool,
}

#[derive(Clone, Debug)]
enum UrlOverride {
    Environment { roots_from_file: bool },
    File,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Fields {
    url: Option<String>,
    root_keys: Option<Vec<RootKey>>,
    oidc_audience: Option<String>,
    oauth_client_id: Option<String>,
    cooling_days: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RootKey {
    key_id: String,
    public: String,
}

#[derive(Debug)]
pub struct RegistryConfigError {
    cause: String,
    help: Option<String>,
}

impl RegistryConfigError {
    fn new(cause: impl Into<String>) -> Self {
        Self {
            cause: cause.into(),
            help: None,
        }
    }
}

impl fmt::Display for RegistryConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.cause)
    }
}

impl Error for RegistryConfigError {}

impl From<RegistryConfigError> for Diagnostic {
    fn from(error: RegistryConfigError) -> Self {
        let diagnostic = Diagnostic::new(
            "could not load the registry configuration",
            ExitCode::Failure,
        )
        .cause(error.cause);
        if let Some(help) = error.help {
            diagnostic.help(help)
        } else {
            diagnostic
        }
    }
}

impl RegistryConfig {
    pub fn load(scope: &ScopeEnv) -> Result<Self, RegistryConfigError> {
        Self::load_from_environment(scope, |name| {
            env::var(name).map(Some).or_else(|error| match error {
                env::VarError::NotPresent => Ok(None),
                env::VarError::NotUnicode(_) => Err(RegistryConfigError::new(format!(
                    "{name} is not valid UTF-8"
                ))),
            })
        })
    }

    pub(super) fn load_from_environment(
        scope: &ScopeEnv,
        read: impl Fn(&str) -> Result<Option<String>, RegistryConfigError>,
    ) -> Result<Self, RegistryConfigError> {
        let url = read("KNACKSACK_REGISTRY_URL")?;
        let root_keys = read("KNACKSACK_REGISTRY_ROOT_KEYS")?;
        let oidc_audience = read(OIDC_AUDIENCE_ENV)?;
        let oauth_client_id = read("KNACKSACK_REGISTRY_OAUTH_CLIENT_ID")?;
        Self::load_with_pins(
            scope,
            RegistryOverrides {
                url: url.as_deref(),
                root_keys: root_keys.as_deref(),
                oidc_audience: oidc_audience.as_deref(),
                oauth_client_id: oauth_client_id.as_deref(),
            },
            BUILT_IN,
        )
    }

    pub fn load_with(
        scope: &ScopeEnv,
        url: Option<&str>,
        root_keys: Option<&str>,
    ) -> Result<Self, RegistryConfigError> {
        Self::load_with_pins(
            scope,
            RegistryOverrides {
                url,
                root_keys,
                ..RegistryOverrides::default()
            },
            BUILT_IN,
        )
    }

    pub(super) fn load_with_pins(
        scope: &ScopeEnv,
        overrides: RegistryOverrides<'_>,
        pins: Pins<'_>,
    ) -> Result<Self, RegistryConfigError> {
        let path = global_dir(scope)
            .map_err(|error| RegistryConfigError::new(error.to_string()))?
            .join("registry.toml");
        let invalid =
            |reason: &str| RegistryConfigError::new(format!("{}: {reason}", path.display()));
        let fields: Fields = match File::open(&path) {
            Ok(file) => {
                let metadata = file
                    .metadata()
                    .map_err(|error| invalid(&error.to_string()))?;
                if !metadata.is_file() {
                    return Err(invalid("expected a regular configuration file"));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{MetadataExt, PermissionsExt};
                    if metadata.permissions().mode() & 0o022 != 0 {
                        return Err(invalid(
                            "refusing a group- or world-writable configuration file",
                        ));
                    }
                    let directory_path = path.parent().expect("config directory");
                    let directory = std::fs::metadata(directory_path)
                        .map_err(|error| invalid(&error.to_string()))?;
                    let mode = directory.permissions().mode() & 0o7777;
                    let write_bits = match mode & 0o022 {
                        0o020 => Some("g-w"),
                        0o002 => Some("o-w"),
                        0o022 => Some("go-w"),
                        _ => None,
                    };
                    if let Some(write_bits) = write_bits {
                        let argument =
                            crate::sync::edit::quote_argument(&directory_path.to_string_lossy());
                        return Err(RegistryConfigError {
                            help: Some(format!("`chmod {write_bits} {argument}`")),
                            ..invalid(&format!(
                                "refusing a group- or world-writable configuration directory (mode {mode:04o})"
                            ))
                        });
                    }
                    let effective_user = rustix::process::geteuid().as_raw();
                    if !trusted_config_owner(directory.uid(), effective_user) {
                        return Err(invalid(
                            "the configuration directory must be owned by root or the current user",
                        ));
                    }
                    if !trusted_config_owner(metadata.uid(), effective_user) {
                        return Err(invalid(
                            "the configuration file must be owned by root or the current user",
                        ));
                    }
                }
                let mut text = String::new();
                file.take(MAX_CONFIG_BYTES + 1)
                    .read_to_string(&mut text)
                    .map_err(|error| invalid(&error.to_string()))?;
                if text.len() as u64 > MAX_CONFIG_BYTES {
                    return Err(invalid("configuration exceeds 64 KiB"));
                }
                toml::from_str(&text).map_err(|error| invalid(error.message()))?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Fields::default(),
            Err(error) => return Err(invalid(&error.to_string())),
        };
        let file_url = fields.url.as_deref();
        let configured_url = file_url.unwrap_or(pins.url);
        let path_label = path.display().to_string();
        let configured_origin = file_url.map_or("built-in", |_| path_label.as_str());
        let url_origin = overrides
            .url
            .map_or(configured_origin, |_| "KNACKSACK_REGISTRY_URL");
        let (url, host) = canonical_url(overrides.url.unwrap_or(configured_url))
            .map_err(|error| RegistryConfigError::new(format!("{url_origin}: {error}")))?;

        // A URL that does not parse never counts as the same registry.
        let env_url_changed = overrides.url.is_some()
            && canonical_url(configured_url).map_or(true, |(configured, _)| configured != url);
        let pinned_url_changed = canonical_url(pins.url).map_or(true, |(pinned, _)| pinned != url);
        let file_has_roots = fields.root_keys.is_some();
        if !pins.root_keys.is_empty() && fields.root_keys.as_ref().is_some_and(Vec::is_empty) {
            return Err(invalid(
                "root_keys is empty; omit root_keys to use the built-in roots, or supply replacement keys",
            ));
        }
        let url_overridden_without_roots =
            if overrides.root_keys.is_some() || (!pinned_url_changed && !file_has_roots) {
                None
            } else if env_url_changed {
                Some(UrlOverride::Environment {
                    roots_from_file: file_has_roots,
                })
            } else if !pins.is_placeholder() && pinned_url_changed && !file_has_roots {
                Some(UrlOverride::File)
            } else {
                None
            };

        let (root_keys, roots_origin) = if let Some(keys) = overrides.root_keys {
            let keys = if keys.trim().is_empty() {
                Vec::new()
            } else {
                keys.split(',')
                    .map(|pair| {
                        let (key_id, public) = pair.trim().split_once(':').ok_or_else(|| {
                            RegistryConfigError::new(
                                "KNACKSACK_REGISTRY_ROOT_KEYS requires key_id:base64 pairs",
                            )
                        })?;
                        Ok(RootKey {
                            key_id: key_id.into(),
                            public: public.into(),
                        })
                    })
                    .collect::<Result<_, RegistryConfigError>>()?
            };
            (keys, "KNACKSACK_REGISTRY_ROOT_KEYS")
        } else if let Some(keys) = fields.root_keys {
            (keys, path_label.as_str())
        } else {
            (
                pins.root_keys
                    .iter()
                    .map(|&(key_id, public)| RootKey {
                        key_id: key_id.into(),
                        public: public.into(),
                    })
                    .collect(),
                "built-in",
            )
        };
        let invalid_root =
            |reason: &str| RegistryConfigError::new(format!("{roots_origin}: {reason}"));
        let mut roots = BTreeMap::new();
        for root in root_keys {
            if root.key_id.is_empty()
                || root
                    .key_id
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ':' | ','))
            {
                return Err(invalid_root("invalid root key id"));
            }
            let key = decode_public_key(&root.public).ok_or_else(|| {
                invalid_root("a root public key is not a valid base64 Ed25519 key")
            })?;
            if roots.insert(root.key_id, key).is_some() {
                return Err(invalid_root("duplicate root key id"));
            }
        }

        // Sign-in settings belong to the registry they were configured for.
        let use_file_sign_in = !env_url_changed;
        let oidc_audience = overrides
            .oidc_audience
            .filter(|audience| !audience.trim().is_empty())
            .or(fields.oidc_audience.as_deref().filter(|_| use_file_sign_in))
            .or((!pinned_url_changed).then_some(pins.oidc_audience))
            .map(str::to_owned);
        let oauth_client_id = overrides
            .oauth_client_id
            .filter(|id| !id.trim().is_empty())
            .or(fields
                .oauth_client_id
                .as_deref()
                .filter(|_| use_file_sign_in))
            .or(pins.oauth_client_id.filter(|_| !pinned_url_changed))
            .map(str::to_owned);

        Ok(Self {
            url,
            host,
            roots,
            path,
            oidc_audience,
            oauth_client_id,
            cooling_days: fields.cooling_days,
            url_overridden_without_roots,
            empty_env_roots: overrides
                .root_keys
                .is_some_and(|keys| keys.trim().is_empty()),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn root_key(&self, key_id: &str) -> Option<&VerifyingKey> {
        self.roots.get(key_id)
    }

    /// Write commands send credentials, so a replacement URL needs its own roots.
    pub fn require_trusted_for_write(&self) -> Result<(), Diagnostic> {
        self.require_configured()?;
        if let Some(origin) = &self.url_overridden_without_roots {
            let (cause, help) = match origin {
                UrlOverride::Environment { roots_from_file } => {
                    let roots_source = if *roots_from_file {
                        format!("root keys from {}", self.path.display())
                    } else {
                        "the built-in root keys".into()
                    };
                    (
                        format!("KNACKSACK_REGISTRY_URL changes the registry URL, and {roots_source} belong to the configured registry"),
                        "set KNACKSACK_REGISTRY_ROOT_KEYS (key_id:base64 pairs) together with KNACKSACK_REGISTRY_URL, or unset KNACKSACK_REGISTRY_URL".into(),
                    )
                }
                UrlOverride::File => (
                    format!(
                        "{} replaces the built-in URL, whose root keys belong to the built-in registry",
                        self.path.display()
                    ),
                    format!(
                        "set root_keys (key_id and public) in {}, or remove its url",
                        self.path.display()
                    ),
                ),
            };
            return Err(Diagnostic::new(
                "the registry URL override has no root keys of its own",
                ExitCode::Failure,
            )
            .cause(cause)
            .help(help));
        }
        Ok(())
    }

    pub fn require_configured(&self) -> Result<(), Diagnostic> {
        if self.host == "registry.invalid" || self.roots.is_empty() {
            let (cause, help) = if self.empty_env_roots {
                (
                    "KNACKSACK_REGISTRY_ROOT_KEYS is empty",
                    "`unset KNACKSACK_REGISTRY_ROOT_KEYS`".to_owned(),
                )
            } else {
                (
                    "registry.toml sets no URL or root keys",
                    format!(
                        "set url and root_keys (key_id and public) in {}",
                        self.path.display()
                    ),
                )
            };
            return Err(
                Diagnostic::new("no registry is configured", ExitCode::Failure)
                    .cause(cause)
                    .help(help),
            );
        }
        Ok(())
    }
}

fn canonical_url(text: &str) -> Result<(String, String), TransportError> {
    parse_url(text, false).map(|parts| {
        let url = format!(
            "{}://{}{}",
            parts.scheme,
            parts.authority(),
            parts.path.trim_end_matches('/')
        );
        (url, parts.host)
    })
}

#[cfg(unix)]
fn trusted_config_owner(owner: u32, effective_user: u32) -> bool {
    owner == 0 || owner == effective_user
}

#[cfg(all(test, unix))]
#[test]
fn registry_configuration_trusts_only_root_and_the_effective_user() {
    assert!(trusted_config_owner(0, 1234));
    assert!(trusted_config_owner(1234, 1234));
    assert!(!trusted_config_owner(5678, 1234));
    assert!(!trusted_config_owner(1234, 0));
}
