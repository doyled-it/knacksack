use std::collections::{BTreeMap, BTreeSet};

use knacksack::{
    agents::parts,
    manifest::{self, Agent, Dependency, Manifest, Powers},
};
use knacksack_index::{
    ApprovalKind,
    checksum::{Domain, Entry, EntryKind, checksum},
    executable::{executable_parts_digest, is_executable_part},
    registry::{
        DependencyRecord, ExecutableRecord, MAX_PACKAGE_LINE_BYTES, PackageFile, PackageKey,
        PublishChecks, PublishRecord, Publisher, Timestamp, UNDECLARED_CONTENT_FLAG,
    },
    source::{SourceId, normalize_subdir},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    auth::{Proof, canonical_repo, check_first_publish_age, valid_commit, workflow_path},
    config::ServiceConfig,
    names::check_new_name,
    scan::{ScanFile, scan},
    tarball::read_tarball,
    text::{check_description, check_entry_text, check_text},
    traits::{CompareStatus, GitHub, ServiceError, Status},
};

const MAX_DEPENDENCIES: usize = 100;
const MAX_FLAGS: usize = 200;
/// Starts of the flags `undeclared_flags` writes: one per kind, and a digest of what
/// those files load, so a changed file with the same name is also a change.
const UNDECLARED_PREFIXES: [&str; 3] = [
    "undeclared hooks: ",
    "undeclared mcp: ",
    UNDECLARED_CONTENT_FLAG,
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PublishRequest {
    pub repo: String,
    pub tag: String,
    pub commit: String,
    pub subdir: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PublishState<'a> {
    pub existing: Option<&'a PackageFile>,
    pub all_keys: &'a [PackageKey],
    pub pinned_workflow: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub struct Verified {
    pub key: PackageKey,
    /// Uses verification time until the caller assigns the actual publication time.
    pub record: PublishRecord,
    pub hold: bool,
    pub flags: Vec<String>,
    pub workflow_to_pin: Option<String>,
}

pub trait ExecSelector {
    fn select(&self, entries: &[Entry], manifest: &Manifest) -> Vec<ExecPart>;
}

pub struct ExecPart {
    pub kind: ApprovalKind,
    pub id: String,
    pub entries: Vec<Entry>,
}

/// Uses the shared PROVISIONAL executable selection rule from issue #17.
pub struct ProvisionalSelector;

impl ExecSelector for ProvisionalSelector {
    fn select(&self, entries: &[Entry], manifest: &Manifest) -> Vec<ExecPart> {
        let selected: Vec<_> = entries
            .iter()
            .filter(|entry| is_executable_part(&entry.path, entry.kind))
            .cloned()
            .collect();
        declared_parts(manifest)
            .map(|(kind, id, _)| ExecPart {
                kind,
                id: id.clone(),
                entries: selected.clone(),
            })
            .collect()
    }
}

pub async fn verify_publish(
    req: &PublishRequest,
    proof: &Proof,
    gh: &impl GitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
) -> Result<Verified, ServiceError> {
    verify(req, proof, gh, cfg, state, now, check_provisional).await
}

pub async fn verify_publish_with_selector(
    req: &PublishRequest,
    proof: &Proof,
    gh: &impl GitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
    selector: &impl ExecSelector,
) -> Result<Verified, ServiceError> {
    verify(req, proof, gh, cfg, state, now, |entries, manifest| {
        check_executables(selector, entries, manifest)
    })
    .await
}

type ExecutableChecks = (Vec<ExecutableRecord>, Vec<String>);

async fn verify(
    req: &PublishRequest,
    proof: &Proof,
    gh: &impl GitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
    check: impl FnOnce(&[Entry], &Manifest) -> Result<ExecutableChecks, ServiceError>,
) -> Result<Verified, ServiceError> {
    let loaded = load_publish(req, proof, gh, cfg, state).await?;
    finish_loaded(req, proof, cfg, state, now, loaded, check)
}

pub(crate) struct LoadedPublish {
    pub key: PackageKey,
    owner_created_at: Timestamp,
    source: SourceId,
    manifest: Manifest,
    entries: Vec<Entry>,
}

pub(crate) async fn load_publish(
    req: &PublishRequest,
    proof: &Proof,
    gh: &impl GitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
) -> Result<LoadedPublish, ServiceError> {
    if cfg.kill_switch {
        return Err(ServiceError::new(
            "publish_disabled",
            Status::Unavailable,
            "registry publishing is paused",
        ));
    }
    let (owner, repo) = canonical_repo(&req.repo).ok_or_else(|| {
        ServiceError::new(
            "invalid_repo",
            Status::BadRequest,
            "expected a GitHub owner/repository name",
        )
    })?;
    authorize_publish(req, proof, state, &owner, &repo)?;
    let subdir = req
        .subdir
        .as_deref()
        .map(normalize_subdir)
        .transpose()
        .map_err(|error| {
            ServiceError::new("invalid_subdir", Status::BadRequest, error.to_string())
        })?;
    let source = SourceId::parse_git(&format!("https://github.com/{repo}"), subdir.as_deref())
        .map_err(|error| {
            ServiceError::new("invalid_repo", Status::BadRequest, error.to_string())
        })?;

    let details = gh.repo(None, &repo).await?;
    if !owner.eq_ignore_ascii_case(&details.owner_login)
        || (details.owner_id, details.id) != (proof.owner_id, proof.repo_id)
    {
        return Err(ServiceError::new(
            "repo_identity_mismatch",
            Status::Forbidden,
            "current GitHub repository identity differs from the publisher proof",
        ));
    }
    if gh.resolve_tag(&repo, &req.tag).await? != req.commit {
        return Err(invalid(
            "tag_commit_mismatch",
            "GitHub tag resolves to a different commit",
        ));
    }
    if !matches!(
        gh.compare(&repo, &details.default_branch, &req.commit)
            .await?,
        CompareStatus::Identical | CompareStatus::Behind
    ) {
        return Err(invalid(
            "commit_unreachable",
            "commit must be reachable from the GitHub default branch",
        ));
    }

    let tarball = gh
        .tarball(&repo, &req.commit, cfg.limits.max_tarball_bytes)
        .await?;
    let entries = read_tarball(&tarball, subdir.as_deref(), &cfg.limits)
        .map_err(|error| invalid("invalid_tarball", error.to_string()))?;
    drop(tarball);
    let manifest = read_manifest(&entries)?;
    let package = manifest
        .package
        .as_ref()
        .ok_or_else(|| invalid("missing_package", "ks.toml must declare a package"))?;
    let key: PackageKey = format!("{owner}/{}", package.name).parse().map_err(|_| {
        invalid(
            "invalid_package_name",
            "manifest package name is invalid for the registry",
        )
    })?;
    Ok(LoadedPublish {
        key,
        owner_created_at: details.owner_created_at,
        source,
        manifest,
        entries,
    })
}

pub(crate) fn finish_publish(
    req: &PublishRequest,
    proof: &Proof,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
    loaded: LoadedPublish,
) -> Result<Verified, ServiceError> {
    finish_loaded(req, proof, cfg, state, now, loaded, check_provisional)
}

fn finish_loaded(
    req: &PublishRequest,
    proof: &Proof,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
    loaded: LoadedPublish,
    check: impl FnOnce(&[Entry], &Manifest) -> Result<ExecutableChecks, ServiceError>,
) -> Result<Verified, ServiceError> {
    let LoadedPublish {
        key,
        owner_created_at,
        source,
        manifest,
        entries,
    } = loaded;
    // Check the state again after deriving the key from the package itself.
    authorize_publish(req, proof, state, &key.owner, &proof.repo)?;
    let package = manifest
        .package
        .as_ref()
        .expect("the loaded package has a manifest");
    if let Some(existing) = state.existing {
        if existing.key != key {
            return Err(invalid(
                "package_name_mismatch",
                "manifest package name differs from the registry package",
            ));
        }
        if existing.version(&package.version).is_some() {
            return Err(ServiceError::new(
                "version_already_published",
                Status::Conflict,
                "this package version is already published",
            ));
        }
        if now < existing.created_at {
            return Err(ServiceError::new(
                "invalid_publish_time",
                Status::Unavailable,
                "service time precedes package creation time",
            ));
        }
    } else {
        if state.all_keys.contains(&key) {
            return Err(ServiceError::new(
                "package_identity_missing",
                Status::Conflict,
                "existing registry package has no identity in the current publish state",
            ));
        }
        check_first_publish_age(owner_created_at, now, cfg)?;
        check_new_name(&key, state.all_keys, cfg).map_err(|error| {
            ServiceError::new("name_unavailable", Status::Conflict, error.to_string())
        })?;
    }
    if !package.version.build.is_empty() {
        return Err(invalid(
            "build_metadata",
            "registry versions must omit build metadata",
        ));
    }
    if !tag_matches(&req.tag, &package.name, &package.version.to_string()) {
        return Err(invalid(
            "tag_version_mismatch",
            "Git tag does not match the manifest package version",
        ));
    }
    check_description(package.description.as_deref())?;

    let dependencies = dependencies(&manifest)?;
    let tree_checksum = checksum(Domain::Tree, &entries)
        .map_err(|error| invalid("invalid_tree", error.to_string()))?;
    let (executables, mut flags) = check(&entries, &manifest)?;
    flags.sort_unstable();
    flags.dedup();
    // Scan flags are one per hit and can be many, so cut those and keep the flags
    // that say a hook or server was not declared.
    let undeclared = undeclared_flags(&entries, &manifest);
    if flags.len() + undeclared.len() > MAX_FLAGS {
        flags.truncate(MAX_FLAGS - 1 - undeclared.len());
        flags.push("truncated".into());
    }
    flags.extend(undeclared);
    flags.sort_unstable();
    flags.dedup();
    for flag in &flags {
        check_text(flag, "registry flag")?;
    }
    let latest = latest_version(state.existing);
    let hold = executable_changes(latest, &executables) || undeclared_changes(latest, &flags);
    let agents = [Agent::Claude, Agent::Codex]
        .into_iter()
        .filter(|agent| {
            [manifest.agents.as_ref(), package.agents.as_ref()]
                .into_iter()
                .flatten()
                .all(|agents| agents.contains(agent))
        })
        .collect();
    let record = PublishRecord {
        version: package.version.clone(),
        source,
        commit: req.commit.clone(),
        tag: req.tag.clone(),
        checksum: tree_checksum,
        dependencies,
        executables,
        agents,
        description: package.description.clone(),
        checks: PublishChecks {
            manifest_valid: true,
            flagged: flags.clone(),
        },
        publisher: proof.method,
        published_at: now,
    };
    let workflow_to_pin = if state.pinned_workflow.is_none() && proof.method == Publisher::Oidc {
        proof.workflow_path().map(str::to_owned)
    } else {
        None
    };
    check_declared_powers(&record)?;
    if publish_event(&record, now).to_string().len() > MAX_PACKAGE_LINE_BYTES {
        return Err(invalid(
            "publish_line_too_long",
            "serialized publish line exceeds 65536 bytes",
        ));
    }
    Ok(Verified {
        key,
        record,
        hold,
        flags,
        workflow_to_pin,
    })
}

fn authorize_publish(
    req: &PublishRequest,
    proof: &Proof,
    state: PublishState<'_>,
    owner: &str,
    repo: &str,
) -> Result<(), ServiceError> {
    if proof.repo != repo || proof.owner != owner || proof.owner_id == 0 || proof.repo_id == 0 {
        return Err(ServiceError::new(
            "publisher_repo_mismatch",
            Status::Forbidden,
            "publisher proof belongs to a different GitHub repository",
        ));
    }
    if let Some(existing) = state.existing
        && (existing.key.owner != owner || existing.latest_ids() != (proof.owner_id, proof.repo_id))
    {
        return Err(ServiceError::new(
            "package_identity_mismatch",
            Status::Forbidden,
            "GitHub repository cannot publish to the recorded registry identity",
        ));
    }
    if !valid_commit(&req.commit) {
        return Err(ServiceError::new(
            "invalid_commit",
            Status::BadRequest,
            "commit must contain 40 lowercase hexadecimal digits",
        ));
    }
    if req.tag.is_empty()
        || req.tag.len() > 256
        || matches!(req.tag.as_str(), "." | "..")
        || req.tag.starts_with(['-', '+'])
        || !req
            .tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
    {
        return Err(ServiceError::new(
            "invalid_tag",
            Status::BadRequest,
            "tag must be a package version tag",
        ));
    }
    if proof.method == Publisher::Oidc {
        if proof.sha.as_deref() != Some(req.commit.as_str())
            || proof
                .tag_ref
                .as_deref()
                .and_then(|tag| tag.strip_prefix("refs/tags/"))
                != Some(req.tag.as_str())
        {
            return Err(ServiceError::new(
                "oidc_publish_mismatch",
                Status::Forbidden,
                "OIDC proof must name the requested commit and tag",
            ));
        }
        let workflow = proof.workflow_path().ok_or_else(|| {
            ServiceError::new(
                "workflow_mismatch",
                Status::Forbidden,
                "OIDC proof must name its GitHub workflow",
            )
        })?;
        if state
            .pinned_workflow
            .is_some_and(|pinned| workflow_path(pinned) != workflow)
        {
            return Err(ServiceError::new(
                "workflow_mismatch",
                Status::Forbidden,
                "OIDC workflow does not match the package's pinned workflow",
            ));
        }
    }
    Ok(())
}

fn read_manifest(entries: &[Entry]) -> Result<Manifest, ServiceError> {
    let entry = entries
        .iter()
        .find(|entry| entry.path == "ks.toml" && entry.kind != EntryKind::Symlink)
        .ok_or_else(|| {
            invalid(
                "missing_manifest",
                "package directory must contain a regular ks.toml",
            )
        })?;
    let text = std::str::from_utf8(&entry.bytes)
        .map_err(|_| invalid("invalid_manifest", "ks.toml must use UTF-8"))?;
    if let Ok(document) = text.parse::<toml::Table>() {
        let description = document
            .get("package")
            .and_then(|package| package.get("description"))
            .and_then(toml::Value::as_str);
        check_description(description)?;
        for (section, field) in [
            ("dependencies", "dependency name"),
            ("hooks", "hook ID"),
            ("mcp", "server ID"),
        ] {
            if let Some(table) = document.get(section).and_then(toml::Value::as_table) {
                for id in table.keys() {
                    check_entry_text(id, field)?;
                }
            }
        }
    }
    manifest::parse(text).map_err(|error| invalid("invalid_manifest", error.to_string()))
}

fn tag_matches(tag: &str, name: &str, version: &str) -> bool {
    tag == version
        || tag.strip_prefix('v') == Some(version)
        || tag
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix("--v").or_else(|| rest.strip_prefix("-v")))
            == Some(version)
}

fn dependencies(manifest: &Manifest) -> Result<Vec<DependencyRecord>, ServiceError> {
    if manifest.dependencies.len() > MAX_DEPENDENCIES {
        return Err(invalid(
            "too_many_dependencies",
            "published packages may declare at most 100 dependencies",
        ));
    }
    manifest
        .dependencies
        .iter()
        .map(|(name, dependency)| {
            let missing_source = || {
                invalid(
                    "invalid_dependency_source",
                    format!("dependency {name:?} requires a Git source"),
                )
            };
            let Dependency::Table(spec) = dependency else {
                return Err(missing_source());
            };
            let git = spec.git.as_deref().ok_or_else(missing_source)?;
            let source = SourceId::parse_git(git, spec.subdir.as_deref()).map_err(|error| {
                invalid(
                    "invalid_dependency_source",
                    format!("dependency {name:?}: {error}"),
                )
            })?;
            Ok(DependencyRecord {
                name: name.clone(),
                req: spec.version.clone().unwrap_or_default(),
                source,
            })
        })
        .collect()
}

/// Refuse a record whose declared powers do not hash to its powers digest, so the
/// index never holds a table that a client would reject.
fn check_declared_powers(record: &PublishRecord) -> Result<(), ServiceError> {
    for executable in &record.executables {
        executable
            .check_declared()
            .map_err(|error| invalid("powers_digest_mismatch", error.to_string()))?;
    }
    Ok(())
}

/// Hook and MCP files an agent loads that the manifest declares no powers table for.
/// The provisional executable selector only sees declared tables, so this keeps the
/// gap visible as a flag. A file counts only when the installer would load a hook or
/// server from it, and the file names come from the installer's own constants.
fn undeclared_flags(entries: &[Entry], manifest: &Manifest) -> Vec<String> {
    use serde_json::Value;
    let read = |path: &str| -> Option<Value> {
        let entry = entries
            .iter()
            .find(|entry| entry.path == path && entry.kind != EntryKind::Symlink)?;
        let bytes = entry
            .bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&entry.bytes);
        serde_json::from_slice(bytes).ok()
    };
    let has_hooks = |events: &Value| {
        events.as_object().is_some_and(|events| {
            events.values().any(|groups| {
                groups.as_array().is_some_and(|groups| {
                    groups.iter().any(|group| {
                        group
                            .get("hooks")
                            .and_then(Value::as_array)
                            .is_some_and(|hooks| !hooks.is_empty())
                    })
                })
            })
        })
    };
    let has_servers = |servers: &Value| servers.as_object().is_some_and(|map| !map.is_empty());
    // A string names another file, which the installer then requires, so it counts.
    let hooks_in_plugin = |value: &Value| match value.get("hooks") {
        Some(Value::String(_)) => true,
        Some(inline) => has_hooks(inline.get("hooks").unwrap_or(inline)),
        None => false,
    };
    let servers_in_plugin = |value: &Value| match value.get("mcpServers") {
        Some(Value::String(_)) => true,
        Some(inline) => has_servers(inline),
        None => false,
    };

    // Each entry is a file and the part of it that loads something, so a plugin
    // manifest's version number does not count as content.
    let mut hooks: Vec<(&str, Value)> = Vec::new();
    let mut mcp: Vec<(&str, Value)> = Vec::new();
    if let Some(found) = read(parts::DEFAULT_HOOKS)
        .and_then(|file| file.get("hooks").cloned())
        .filter(has_hooks)
    {
        hooks.push((parts::DEFAULT_HOOKS, found));
    }
    for path in parts::MCP_FILES {
        let loads = read(path).and_then(|file| {
            let servers = file.get("mcpServers").cloned().unwrap_or(file);
            has_servers(&servers).then_some(servers)
        });
        if let Some(servers) = loads {
            mcp.push((path, servers));
        }
    }
    for path in parts::MANIFESTS {
        if let Some(file) = read(path) {
            if hooks_in_plugin(&file) {
                hooks.push((path, file["hooks"].clone()));
            }
            if servers_in_plugin(&file) {
                mcp.push((path, file["mcpServers"].clone()));
            }
        }
    }
    let mut flags = Vec::new();
    let mut content = Sha256::new();
    for (label, declared, mut found) in [
        ("hooks", !manifest.hooks.is_empty(), hooks),
        ("mcp", !manifest.mcp.is_empty(), mcp),
    ] {
        found.sort_unstable_by(|a, b| a.0.cmp(b.0));
        if !declared && !found.is_empty() {
            let paths: Vec<_> = found.iter().map(|(path, _)| *path).collect();
            flags.push(format!("undeclared {label}: {}", paths.join(", ")));
            // The file names alone would let a later version change what a file
            // loads and keep the same flag, so the loaded part is hashed as well.
            for (path, part) in &found {
                let part = part.to_string();
                let mut fields = vec![label.as_bytes(), path.as_bytes(), part.as_bytes()];
                // A string names another file that the installer loads, so its bytes count.
                let target = serde_json::from_str::<String>(&part)
                    .ok()
                    .and_then(|name| normalize_subdir(&name).ok());
                // Compare without case, because the installer can resolve the name that way.
                let target = target.map(|target| target.to_lowercase());
                for entry in entries
                    .iter()
                    .filter(|entry| target.as_deref() == Some(entry.path.to_lowercase().as_str()))
                {
                    fields.push(entry.path.as_bytes());
                    fields.push(&entry.bytes);
                }
                for bytes in fields {
                    content.update((bytes.len() as u64).to_le_bytes());
                    content.update(bytes);
                }
            }
        }
    }
    if !flags.is_empty() {
        // Declared hooks are held on this same digest, so the scripts they run count.
        let parts =
            executable_parts_digest(entries).map_or_else(|e| e.to_string(), |d| d.to_string());
        content.update(parts.as_bytes());
        flags.push(format!(
            "{UNDECLARED_CONTENT_FLAG}sha256:{:x}",
            content.finalize()
        ));
    }
    flags
}

fn declared_parts(manifest: &Manifest) -> impl Iterator<Item = (ApprovalKind, &String, &Powers)> {
    manifest
        .hooks
        .iter()
        .map(|(id, powers)| (ApprovalKind::Hook, id, powers))
        .chain(
            manifest
                .mcp
                .iter()
                .map(|(id, powers)| (ApprovalKind::Mcp, id, powers)),
        )
}

fn check_provisional(
    entries: &[Entry],
    manifest: &Manifest,
) -> Result<ExecutableChecks, ServiceError> {
    let files = scan_files(
        entries
            .iter()
            .filter(|entry| is_executable_part(&entry.path, entry.kind)),
    );
    if manifest.hooks.is_empty() && manifest.mcp.is_empty() {
        let mut flags = scan(&files, &Powers::default());
        flags.sort_unstable();
        return Ok((Vec::new(), flags));
    }
    let digest = executable_parts_digest(entries)
        .map_err(|error| invalid("invalid_executable", error.to_string()))?;
    let mut scanned = BTreeSet::new();
    let mut flags = BTreeSet::new();
    let executables = declared_parts(manifest)
        .map(|(kind, id, powers)| {
            let declared = powers.table();
            let powers_digest = declared.digest();
            if scanned.insert(powers_digest.clone()) {
                flags.extend(scan(&files, powers));
            }
            ExecutableRecord {
                kind,
                id: id.clone(),
                digest: digest.clone(),
                powers: powers_digest,
                declared,
            }
        })
        .collect();
    Ok((executables, flags.into_iter().collect()))
}

fn check_executables(
    selector: &impl ExecSelector,
    entries: &[Entry],
    manifest: &Manifest,
) -> Result<ExecutableChecks, ServiceError> {
    let mut executables = Vec::new();
    let mut flags = BTreeSet::new();
    let mut scanned_paths = BTreeSet::new();
    let mut powers_by_part: BTreeMap<_, _> = declared_parts(manifest)
        .map(|(kind, id, powers)| ((kind, id.clone()), powers))
        .collect();
    let invalid_selection = || {
        ServiceError::new(
            "invalid_exec_selection",
            Status::Unavailable,
            "executable selector must return exactly one part for each hook and MCP server",
        )
    };
    for part in selector.select(entries, manifest) {
        let powers = powers_by_part
            .remove(&(part.kind, part.id.clone()))
            .ok_or_else(invalid_selection)?;
        let digest = checksum(Domain::Exec, &part.entries)
            .map_err(|error| invalid("invalid_executable", error.to_string()))?;
        let files = scan_files(&part.entries);
        scanned_paths.extend(files.iter().map(|file| file.path.to_owned()));
        flags.extend(scan(&files, powers));
        let declared = powers.table();
        executables.push(ExecutableRecord {
            kind: part.kind,
            id: part.id,
            digest,
            powers: declared.digest(),
            declared,
        });
    }
    if !powers_by_part.is_empty() {
        return Err(invalid_selection());
    }
    let unscanned = entries.iter().filter(|entry| {
        is_executable_part(&entry.path, entry.kind) && !scanned_paths.contains(&entry.path)
    });
    flags.extend(scan(&scan_files(unscanned), &Powers::default()));
    executables.sort_unstable_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    Ok((executables, flags.into_iter().collect()))
}

fn scan_files<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<ScanFile<'a>> {
    entries
        .into_iter()
        .filter(|entry| entry.kind != EntryKind::Symlink)
        .map(|entry| ScanFile {
            path: &entry.path,
            bytes: &entry.bytes,
        })
        .collect()
}

/// The version a new publish is compared with: the latest non-yanked one by publish time.
fn latest_version(existing: Option<&PackageFile>) -> Option<&PublishRecord> {
    existing?
        .versions
        .values()
        .filter(|version| version.yank.is_none())
        .max_by_key(|version| version.record.published_at)
        .map(|version| &version.record)
}

fn executable_changes(latest: Option<&PublishRecord>, executables: &[ExecutableRecord]) -> bool {
    let Some(latest) = latest else {
        return !executables.is_empty();
    };
    let mut previous: Vec<_> = latest.executables.iter().collect();
    previous.sort_unstable_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    previous.into_iter().ne(executables.iter())
}

/// Hook and MCP files that ship with no declared table get the same hold as declared
/// ones, so leaving the table out never skips it. A first publish is held when the
/// flag fires, and a later one when its flags differ from the latest version's.
fn undeclared_changes(latest: Option<&PublishRecord>, flags: &[String]) -> bool {
    let undeclared = |flags: &[String]| {
        let mut found: Vec<String> = flags
            .iter()
            .filter(|flag| UNDECLARED_PREFIXES.iter().any(|p| flag.starts_with(p)))
            .cloned()
            .collect();
        found.sort_unstable();
        found
    };
    let now = undeclared(flags);
    match latest {
        None => !now.is_empty(),
        Some(latest) => undeclared(&latest.checks.flagged) != now,
    }
}

pub(crate) fn publish_event(record: &PublishRecord, now: Timestamp) -> serde_json::Value {
    let publisher = match record.publisher {
        Publisher::Oidc => "oidc",
        Publisher::Device => "device",
    };
    json!({
        "v": 1, "type": "publish", "version": record.version, "source": record.source.as_str(),
        "commit": record.commit, "tag": record.tag, "checksum": record.checksum,
        "dependencies": record.dependencies.iter().map(|dep| json!({"name": dep.name, "req": dep.req, "source": dep.source.as_str()})).collect::<Vec<_>>(),
        "executables": record.executables.iter().map(|part| json!({"kind": part.kind.as_str(), "id": part.id, "digest": part.digest, "powers": part.powers, "declared": part.declared})).collect::<Vec<_>>(),
        "agents": record.agents.iter().map(|agent| agent.as_str()).collect::<Vec<_>>(),
        "description": record.description, "checks": {"manifest_valid": record.checks.manifest_valid, "flagged": record.checks.flagged},
        "publisher": publisher, "published_at": now.to_string()
    })
}

fn invalid(kind: &'static str, message: impl Into<String>) -> ServiceError {
    ServiceError::new(kind, Status::Unprocessable, message)
}

#[cfg(test)]
mod tests;
