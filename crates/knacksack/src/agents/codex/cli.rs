use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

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
    list_with_clock(env, None, Instant::now)
}

pub(super) fn list_selected(env: &AgentEnv, name: &str) -> Result<Inventory, AdapterError> {
    list_with_clock(env, Some(name), Instant::now)
}

pub(super) fn list_with_clock(
    env: &AgentEnv,
    selected: Option<&str>,
    now: impl Fn() -> Instant,
) -> Result<Inventory, AdapterError> {
    let deadline = now() + Duration::from_secs(60);
    let remaining = || deadline.saturating_duration_since(now());
    let markets = marketplace_details(env, remaining())?;
    let remote: BTreeSet<_> = markets
        .iter()
        .filter(|market| market.is_remote_catalog())
        .map(|market| market.name.as_str())
        .collect();
    let mut plugins = Vec::new();
    let mut seen = BTreeSet::new();
    for market in &markets {
        let name = market.name.as_str();
        if selected.is_none_or(|selected| selected == name)
            && !remote.contains(name)
            && seen.insert(name)
        {
            plugins.extend(list_marketplace_with_budget(env, name, remaining())?);
        }
    }
    Ok(Inventory {
        plugins,
        remote_catalogs: remote.into_iter().map(display_marketplace).collect(),
    })
}

pub(super) fn list_marketplace(env: &AgentEnv, name: &str) -> Result<Vec<Plugin>, AdapterError> {
    list_marketplace_with_budget(env, name, Duration::MAX)
}

fn list_marketplace_with_budget(
    env: &AgentEnv,
    name: &str,
    remaining: Duration,
) -> Result<Vec<Plugin>, AdapterError> {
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
    if remaining.is_zero() {
        return Err(failed("the 60-second inventory deadline elapsed".into()));
    }
    let option = format!("--marketplace={name}");
    let mut spec = spec(env, ["plugin", "list", "--json", &option]);
    spec.timeout = spec.timeout.min(remaining);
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
    Ok(marketplace_details(env, Duration::MAX)?
        .into_iter()
        .map(|market| market.name)
        .collect::<BTreeSet<_>>()
        .into_iter()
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

fn marketplace_details(
    env: &AgentEnv,
    remaining: Duration,
) -> Result<Vec<Marketplace>, AdapterError> {
    #[derive(Deserialize)]
    struct Listing {
        marketplaces: Vec<Marketplace>,
    }
    let mut spec = spec(env, ["plugin", "marketplace", "list", "--json"]);
    if remaining.is_zero() {
        return Err(error(&spec, "the 60-second inventory deadline elapsed"));
    }
    spec.timeout = spec.timeout.min(remaining);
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
