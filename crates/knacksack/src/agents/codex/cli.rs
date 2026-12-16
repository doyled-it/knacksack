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
    let output = env.runner.run(spec).map_err(|source| error(spec, source))?;
    if output.status == 0 {
        return Ok(output);
    }
    let message = if output.stderr.trim().is_empty() {
        format!("exited with status {}", output.status)
    } else {
        output.stderr.trim().to_owned()
    };
    Err(error(spec, message))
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

pub(super) fn list(env: &AgentEnv) -> Result<Vec<Plugin>, AdapterError> {
    #[derive(Deserialize)]
    struct PluginList {
        installed: Vec<Plugin>,
    }
    let spec = spec(env, ["plugin", "list", "--json"]);
    let response: PluginList =
        serde_json::from_str(&run(env, &spec)?.stdout).map_err(|source| {
            error(
                &spec,
                format!(
                    "invalid plugin list JSON at line {} column {}",
                    source.line(),
                    source.column()
                ),
            )
        })?;
    Ok(response.installed)
}

pub(super) fn marketplaces(env: &AgentEnv) -> Result<Vec<String>, AdapterError> {
    #[derive(Deserialize)]
    struct Listing {
        marketplaces: Vec<Marketplace>,
    }
    #[derive(Deserialize)]
    struct Marketplace {
        name: String,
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
    Ok(listing
        .marketplaces
        .into_iter()
        .map(|market| market.name)
        .collect())
}
