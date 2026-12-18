use std::collections::BTreeSet;

use serde::Deserialize;

use crate::agents::{
    AdapterError, AgentEnv,
    env::{CommandOutput, CommandSpec},
};

pub(super) fn spec<const N: usize>(env: &AgentEnv, args: [&str; N]) -> CommandSpec {
    let mut spec = env.spec("codex", args.into_iter().map(str::to_owned).collect());
    spec.cwd = env.home.is_absolute().then(|| env.home.clone());
    spec
}

pub(super) fn error(spec: &CommandSpec, message: impl ToString) -> AdapterError {
    let args = spec
        .args
        .iter()
        .map(|arg| {
            if arg
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"@-_/.".contains(&byte))
            {
                arg.clone()
            } else {
                format!("{arg:?}")
            }
        })
        .collect::<Vec<_>>();
    AdapterError::Command {
        command: format!("{} {}", spec.program, args.join(" ")),
        message: message.to_string(),
    }
}

pub(super) fn run(env: &AgentEnv, spec: &CommandSpec) -> Result<CommandOutput, AdapterError> {
    run_command(env, spec).map_err(|message| error(spec, message))
}

fn run_command(env: &AgentEnv, spec: &CommandSpec) -> Result<CommandOutput, String> {
    let output = env.runner.run(spec).map_err(|source| source.to_string())?;
    if output.status == 0 {
        return Ok(output);
    }
    let mut message = output.failure_detail();
    if message.is_empty() {
        message = format!("exited with status {}", output.status);
    }
    Err(message)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plugin {
    pub(super) plugin_id: String,
    pub(super) name: String,
    pub(super) marketplace_name: String,
    pub(super) enabled: bool,
    pub(super) version: Option<String>,
    pub(super) source: Option<serde_json::Value>,
    // Native metadata is advisory. Managed installs can be verified without it.
    pub(super) marketplace_source: Option<serde_json::Value>,
}

pub(super) struct Inventory {
    pub(super) plugins: Vec<Plugin>,
    pub(super) remote_catalogs: BTreeSet<String>,
}

pub(super) fn list(env: &AgentEnv) -> Result<Inventory, AdapterError> {
    let mut plugins = Vec::new();
    let mut remote_catalogs = BTreeSet::new();
    for market in marketplace_details(env)? {
        plugins.extend(list_marketplace(env, &market.name)?);
        if market.is_remote_catalog() {
            remote_catalogs.insert(display_marketplace(&market.name));
        }
    }
    Ok(Inventory {
        plugins,
        remote_catalogs,
    })
}

pub(super) fn list_marketplace(env: &AgentEnv, name: &str) -> Result<Vec<Plugin>, AdapterError> {
    #[derive(Deserialize)]
    struct PluginList {
        installed: Vec<Plugin>,
    }
    let failed = |message: String| AdapterError::MarketplaceInventory {
        message: format!(
            "could not read the Codex plugin list for marketplace {}: {}",
            display_marketplace(name),
            crate::git::process::redact_stderr(&message)
        ),
    };
    let spec = spec(env, ["plugin", "list", "--json", "-m", name]);
    let output = run_command(env, &spec).map_err(failed)?;
    let response: PluginList = serde_json::from_str(&output.stdout).map_err(|source| {
        failed(format!(
            "invalid plugin list JSON at line {} column {}",
            source.line(),
            source.column()
        ))
    })?;
    Ok(response.installed)
}

fn display_marketplace(name: &str) -> String {
    crate::git::process::redact_stderr(name)
        .escape_debug()
        .to_string()
}

pub(super) fn marketplaces(env: &AgentEnv) -> Result<Vec<String>, AdapterError> {
    Ok(marketplace_details(env)?
        .into_iter()
        .map(|market| market.name)
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marketplace {
    name: String,
    marketplace_source: Option<serde_json::Value>,
}

impl Marketplace {
    fn is_remote_catalog(&self) -> bool {
        self.name.ends_with("-remote")
            || self
                .marketplace_source
                .as_ref()
                .and_then(|source| source["sourceType"].as_str())
                .is_some_and(|kind| {
                    !kind.eq_ignore_ascii_case("local") && !kind.eq_ignore_ascii_case("git")
                })
    }
}

fn marketplace_details(env: &AgentEnv) -> Result<Vec<Marketplace>, AdapterError> {
    #[derive(Deserialize)]
    struct Listing {
        marketplaces: Vec<Marketplace>,
    }
    let spec = spec(env, ["plugin", "marketplace", "list", "--json"]);
    let listing: Listing = serde_json::from_str(&run(env, &spec)?.stdout).map_err(|source| {
        error(
            &spec,
            format!(
                "invalid marketplace list JSON at line {} column {}",
                source.line(),
                source.column()
            ),
        )
    })?;
    if listing
        .marketplaces
        .iter()
        .any(|market| market.name.is_empty())
    {
        return Err(error(&spec, "empty marketplace name"));
    }
    Ok(listing.marketplaces)
}
