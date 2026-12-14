use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fmt,
    fs::File,
    io::{self, Read},
    path::PathBuf,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;

use crate::{
    ExitCode,
    output::diagnostic::Diagnostic,
    scope::{ScopeEnv, global_dir},
};

use super::transport::parse_url;

const PLACEHOLDER: &str = "https://registry.invalid/not-configured";
const MAX_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct RegistryConfig {
    url: String,
    host: String,
    roots: BTreeMap<String, VerifyingKey>,
    path: PathBuf,
    pub oidc_audience: String,
    pub oauth_client_id: Option<String>,
    pub cooling_days: u32,
    /// `KNACKSACK_REGISTRY_URL` replaced the configured URL and no
    /// `KNACKSACK_REGISTRY_ROOT_KEYS` came with it.
    url_overridden_without_roots: bool,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Fields {
    url: String,
    root_keys: Vec<RootKey>,
    oidc_audience: String,
    oauth_client_id: Option<String>,
    cooling_days: u32,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            url: PLACEHOLDER.into(),
            root_keys: Vec::new(),
            oidc_audience: "knacksack-registry".into(),
            oauth_client_id: None,
            cooling_days: 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RootKey {
    key_id: String,
    public: String,
}

#[derive(Debug)]
pub struct RegistryConfigError(String);

impl fmt::Display for RegistryConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for RegistryConfigError {}

impl From<RegistryConfigError> for Diagnostic {
    fn from(error: RegistryConfigError) -> Self {
        Diagnostic::new(
            "could not load the registry configuration",
            ExitCode::Failure,
        )
        .cause(error.to_string())
    }
}

impl RegistryConfig {
    pub fn load(scope: &ScopeEnv) -> Result<Self, RegistryConfigError> {
        let read = |name: &str| {
            env::var(name).map(Some).or_else(|error| match error {
                env::VarError::NotPresent => Ok(None),
                env::VarError::NotUnicode(_) => {
                    Err(RegistryConfigError(format!("{name} is not valid UTF-8")))
                }
            })
        };
        let url = read("KNACKSACK_REGISTRY_URL")?;
        let keys = read("KNACKSACK_REGISTRY_ROOT_KEYS")?;
        Self::load_with(scope, url.as_deref(), keys.as_deref())
    }

    pub fn load_with(
        scope: &ScopeEnv,
        url: Option<&str>,
        root_keys: Option<&str>,
    ) -> Result<Self, RegistryConfigError> {
        let path = global_dir(scope)
            .map_err(|error| RegistryConfigError(error.to_string()))?
            .join("registry.toml");
        let invalid = |reason: &str| RegistryConfigError(format!("{}: {reason}", path.display()));
        let mut fields = match File::open(&path) {
            Ok(file) => {
                let metadata = file
                    .metadata()
                    .map_err(|error| invalid(&error.to_string()))?;
                if !metadata.is_file() {
                    return Err(invalid("expected a regular configuration file"));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o022 != 0 {
                        return Err(invalid(
                            "refusing a group- or world-writable configuration file",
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
        let configured_url = fields.url.clone();
        let env_url_given = url.is_some();
        if let Some(url) = url {
            fields.url = url.into();
        }
        if let Some(keys) = root_keys {
            fields.root_keys = if keys.trim().is_empty() {
                Vec::new()
            } else {
                keys.split(',')
                    .map(|pair| {
                        let (key_id, public) = pair.trim().split_once(':').ok_or_else(|| {
                            invalid("KNACKSACK_REGISTRY_ROOT_KEYS requires key_id:base64 pairs")
                        })?;
                        Ok(RootKey {
                            key_id: key_id.into(),
                            public: public.into(),
                        })
                    })
                    .collect::<Result<_, RegistryConfigError>>()?
            };
        }
        let canonical = |text: &str| {
            parse_url(text, false).map(|parts| {
                let url = format!(
                    "{}://{}{}",
                    parts.scheme,
                    parts.authority(),
                    parts.path.trim_end_matches('/')
                );
                (url, parts.host)
            })
        };
        let (url, host) = canonical(&fields.url).map_err(|error| invalid(&error.to_string()))?;
        // A URL that does not parse never counts as the same registry.
        let url_overridden = canonical(&configured_url)
            .map_or(true, |(configured, _)| configured != url)
            && env_url_given;
        let url_overridden_without_roots = url_overridden && root_keys.is_none();
        if url_overridden {
            // The OAuth app and OIDC audience in the file belong to the configured
            // registry. A token minted for them must not be sent to another one.
            fields.oauth_client_id = None;
            fields.oidc_audience = Fields::default().oidc_audience;
        }
        let mut roots = BTreeMap::new();
        for root in fields.root_keys {
            if root.key_id.is_empty()
                || root
                    .key_id
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ':' | ','))
            {
                return Err(invalid("invalid root key id"));
            }
            let key = decode_key(&root.public)
                .ok_or_else(|| invalid("a root public key is not a valid base64 Ed25519 key"))?;
            if roots.insert(root.key_id, key).is_some() {
                return Err(invalid("duplicate root key id"));
            }
        }
        Ok(Self {
            url,
            host,
            roots,
            path,
            oidc_audience: fields.oidc_audience,
            oauth_client_id: fields.oauth_client_id,
            cooling_days: fields.cooling_days,
            url_overridden_without_roots,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn root_key(&self, key_id: &str) -> Option<&VerifyingKey> {
        self.roots.get(key_id)
    }

    /// Write commands send a credential to the registry, so the pinned roots must
    /// belong to the URL being written to. A URL from the environment brings its
    /// own roots or is refused.
    pub fn require_trusted_for_write(&self) -> Result<(), Diagnostic> {
        self.require_configured()?;
        if self.url_overridden_without_roots {
            return Err(Diagnostic::new(
                "the registry URL override has no root keys of its own",
                ExitCode::Failure,
            )
            .cause(format!(
                "KNACKSACK_REGISTRY_URL replaces the URL in {}, whose root keys belong to the configured registry",
                self.path.display()
            ))
            .help(
                "set KNACKSACK_REGISTRY_ROOT_KEYS (key_id:base64 pairs) together with KNACKSACK_REGISTRY_URL, or unset KNACKSACK_REGISTRY_URL",
            ));
        }
        Ok(())
    }

    pub fn require_configured(&self) -> Result<(), Diagnostic> {
        if self.host == "registry.invalid" || self.roots.is_empty() {
            return Err(
                Diagnostic::new("no registry is configured", ExitCode::Failure)
                    .cause(
                        "the built-in default is a placeholder until the registry service exists",
                    )
                    .help(format!(
                        "set url and root_keys (key_id and public) in {}",
                        self.path.display()
                    )),
            );
        }
        Ok(())
    }
}

pub(super) fn decode_key(value: &str) -> Option<VerifyingKey> {
    let bytes = STANDARD.decode(value).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| !key.is_weak())
}
