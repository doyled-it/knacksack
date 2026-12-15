use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::agents::{AdapterError, AgentEnv, ScopeId};

use super::cli;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Hook {
    pub(super) key: String,
    pub(super) plugin_id: Option<String>,
    pub(super) source: String,
    pub(super) source_path: PathBuf,
    pub(super) handler_type: String,
    pub(super) command: Option<String>,
    pub(super) current_hash: String,
    pub(super) trust_status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Skill {
    pub(super) plugin_id: Option<String>,
    pub(super) path: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct McpStatus {
    pub(super) plugin_id: Option<String>,
    pub(super) name: String,
    pub(super) tools_error: Option<String>,
}

pub(super) fn list(env: &AgentEnv, scope: &ScopeId) -> Result<Vec<Hook>, AdapterError> {
    #[derive(Deserialize)]
    struct HookList {
        data: Vec<HookDirectory>,
    }
    #[derive(Deserialize)]
    struct HookDirectory {
        hooks: Vec<Hook>,
        #[serde(default)]
        errors: Vec<Value>,
    }
    let cwd = cwd(env, scope);
    let result: HookList = request(env, &cwd, "hooks/list", json!({"cwds": [&cwd]}))?;
    if result
        .data
        .iter()
        .any(|directory| !directory.errors.is_empty())
    {
        return Err(cli::error(
            &cli::spec(env, ["app-server", "--stdio"]),
            "Codex reported errors while discovering hooks",
        ));
    }
    Ok(result
        .data
        .into_iter()
        .flat_map(|directory| directory.hooks)
        .collect())
}

pub(super) fn skills(env: &AgentEnv, scope: &ScopeId) -> Result<Vec<Skill>, AdapterError> {
    #[derive(Deserialize)]
    struct Skills {
        data: Vec<SkillDirectory>,
    }
    #[derive(Deserialize)]
    struct SkillDirectory {
        skills: Vec<Skill>,
    }
    let cwd = cwd(env, scope);
    let result: Skills = request(
        env,
        &cwd,
        "skills/list",
        json!({"cwds": [&cwd], "forceReload": true}),
    )?;
    Ok(result
        .data
        .into_iter()
        .flat_map(|directory| directory.skills)
        .collect())
}

pub(super) fn mcp(
    env: &AgentEnv,
    scope: &ScopeId,
    name: &str,
) -> Result<Vec<McpStatus>, AdapterError> {
    #[derive(Deserialize)]
    struct Servers {
        data: Vec<McpStatus>,
    }
    let result: Servers = request(
        env,
        &cwd(env, scope),
        "mcpServerStatus/list",
        json!({"serverName": name, "detail": "toolsAndAuthOnly"}),
    )?;
    Ok(result.data)
}

fn cwd(env: &AgentEnv, scope: &ScopeId) -> PathBuf {
    scope
        .root()
        .map(Path::to_owned)
        .or_else(|| env.home.is_absolute().then(|| env.home.clone()))
        .unwrap_or_else(|| env.codex_dir())
}

fn request<T: DeserializeOwned>(
    env: &AgentEnv,
    cwd: &Path,
    method: &str,
    params: Value,
) -> Result<T, AdapterError> {
    let mut spec = cli::spec(env, ["app-server", "--stdio"]);
    spec.cwd = Some(cwd.to_owned());
    let mut input = Vec::new();
    for request in [
        json!({"id": 1, "method": "initialize", "params": {
            "clientInfo": {"name": "knacksack", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }}),
        json!({"method": "initialized"}),
        json!({"id": 2, "method": method, "params": params}),
    ] {
        serde_json::to_writer(&mut input, &request).map_err(|error| cli::error(&spec, error))?;
        input.push(b'\n');
    }
    spec.stdin = Some(input);
    spec.stop_when = Some(Arc::new(|stdout| response(stdout, 2).is_some()));
    let output = env
        .runner
        .run(&spec)
        .map_err(|error| cli::error(&spec, error))?;
    let reply = response(&output.stdout, 2)
        .ok_or_else(|| cli::error(&spec, format!("no {method} response")))?;
    let result = reply
        .get("result")
        .ok_or_else(|| cli::error(&spec, format!("{method} returned an error")))?;
    serde_json::from_value(result.clone()).map_err(|error| cli::error(&spec, error))
}

fn response(stdout: &str, id: u64) -> Option<Value> {
    stdout
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| {
            message.get("id").and_then(Value::as_u64) == Some(id)
                && (message.get("result").is_some() || message.get("error").is_some())
        })
}
