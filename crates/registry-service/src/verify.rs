use std::collections::{BTreeMap, BTreeSet};

use knacksack_index::manifest::{self, Agent, Dependency, Manifest, Powers};
use knacksack_index::{
    ApprovalKind,
    checksum::{Checksum, Domain, Entry, EntryKind, checksum},
    code::{MAX_INPUT_BYTES, read_parts},
    executable::{EntryFiles, ExecutableParts, approval_parts, executable_parts},
    registry::{
        DependencyRecord, ExecutableRecord, MAX_PACKAGE_LINE_BYTES, PackageFile, PackageKey,
        PublishChecks, PublishRecord, Publisher, Timestamp, UNDECLARED_CONTENT_FLAG,
        is_undeclared_executable_flag, undeclared_flag,
    },
    source::{SourceId, normalize_subdir},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    auth::{Proof, canonical_repo, check_first_publish_age, valid_commit, workflow_path},
    config::ServiceConfig,
    names::check_new_name,
    read::flags_from_findings,
    scan::{ScanFile, file_not_read, scan_file},
    tarball::read_tarball,
    text::{check_description, check_entry_text, check_text},
    traits::{CompareStatus, GitHub, ServiceError, Status},
};

const MAX_DEPENDENCIES: usize = 100;
const MAX_FLAGS: usize = 200;
const MAX_FALLBACK_SCAN_BYTES: usize = 16 * 1024 * 1024;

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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Verified {
    pub key: PackageKey,
    /// Uses verification time until the caller assigns the actual publication time.
    pub record: PublishRecord,
    pub hold: bool,
    pub flags: Vec<String>,
    pub workflow_to_pin: Option<String>,
}

pub async fn verify_publish(
    req: &PublishRequest,
    proof: &Proof,
    gh: &impl GitHub,
    cfg: &ServiceConfig,
    state: PublishState<'_>,
    now: Timestamp,
) -> Result<Verified, ServiceError> {
    let loaded = load_publish(req, proof, gh, cfg, state).await?;
    finish_publish(req, proof, cfg, state, now, loaded)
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
    let (executables, flags) = check_executables(&entries, &manifest)?;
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
            ("lsp", "language server ID"),
            ("monitor", "monitor ID"),
            ("module", "module ID"),
            ("setting", "setting ID"),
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

fn check_executable_declarations(
    selection: &ExecutableParts,
    manifest: &Manifest,
) -> Result<(), ServiceError> {
    let eligible: BTreeSet<_> = approval_parts(selection)
        .map(|part| (ApprovalKind::from(part.kind), part.id.as_str()))
        .collect();
    for kind in ApprovalKind::ALL {
        for id in manifest.powers_table(kind).keys() {
            if !eligible.contains(&(kind, id.as_str())) {
                let mut message = format!("powers table names unknown {} {id:?}", kind.as_str());
                if selection
                    .parts
                    .iter()
                    .any(|part| ApprovalKind::from(part.kind) == kind && part.id == *id)
                {
                    message.push_str(". No supported agent runs this part");
                }
                return Err(invalid("unknown_executable", message));
            }
        }
    }
    Ok(())
}

type ExecutableChecks = (Vec<ExecutableRecord>, Vec<String>);

fn check_executables(
    entries: &[Entry],
    manifest: &Manifest,
) -> Result<ExecutableChecks, ServiceError> {
    let selection = executable_parts(entries, &EntryFiles::new(entries))
        .map_err(|error| invalid("invalid_executable", error.to_string()))?;
    check_executable_declarations(&selection, manifest)?;
    let mut parts: Vec<_> = approval_parts(&selection).collect();
    parts.sort_unstable_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    for part in &parts {
        check_entry_text(&part.id, "executable ID")?;
    }
    let findings = if parts.is_empty() {
        Vec::new()
    } else {
        read_parts(entries, &selection, &parts)
    };
    let files: BTreeMap<_, _> = scan_files(entries).map(|file| (file.path, file)).collect();
    let empty = Powers::default();
    let empty_digest = empty.table().digest();
    let mut flags = BTreeSet::new();
    let mut handled = BTreeSet::new();
    let mut fallback = FallbackScan {
        remaining: MAX_FALLBACK_SCAN_BYTES,
        scanned: BTreeSet::new(),
    };

    let mut executables = Vec::new();
    let mut undeclared_ids = BTreeMap::<_, Vec<_>>::new();
    let mut undeclared_digests = Vec::new();
    for (part, finding) in parts.into_iter().zip(&findings) {
        let kind = ApprovalKind::from(part.kind);
        let powers = manifest.powers_table(kind).get(&part.id);

        let scan_powers = powers.unwrap_or(&empty);
        let declared = scan_powers.table();
        let powers_digest = declared.digest();
        flags_from_findings(&part.id, scan_powers, finding, &mut flags);
        handled.extend(part.definition_paths.iter().map(String::as_str));
        handled.extend(finding.files.read.iter().map(String::as_str));
        for (path, reason) in &finding.files.skipped {
            handled.insert(path);
            if matches!(
                reason.as_str(),
                "language not read" | "Windows batch half not read"
            ) {
                flags.insert(file_not_read(path));
                if let Some(file) = files.get(path.as_str()) {
                    fallback.scan(file, scan_powers, &powers_digest, &mut flags);
                }
            }
        }

        if powers.is_some() {
            executables.push(ExecutableRecord {
                kind,
                id: part.id.clone(),
                digest: Checksum::from_digest(part.digest),
                powers: powers_digest,
                declared,
            });
        } else {
            undeclared_ids
                .entry(kind)
                .or_default()
                .push(part.id.as_str());
            undeclared_digests.push(part.digest);
        }
    }

    // The remaining selected paths have no reading tied to a powers table.
    for file in scan_files(&selection.shared).chain(scan_files(&selection.loaders)) {
        if !handled.contains(file.path) {
            fallback.scan(&file, &empty, &empty_digest, &mut flags);
        }
    }

    let mut undeclared: Vec<_> = undeclared_ids
        .into_iter()
        .map(|(kind, ids)| format!("{}{}", undeclared_flag(kind), ids.join(", ")))
        .collect();
    if !undeclared_digests.is_empty() {
        undeclared_digests.sort_unstable();
        let mut content = Sha256::new();
        for digest in undeclared_digests {
            content.update(digest);
        }
        undeclared.push(format!(
            "{UNDECLARED_CONTENT_FLAG}sha256:{:x}",
            content.finalize()
        ));
    }

    // Keep the undeclared flags even when the scan exceeds the flag limit.
    let mut flags: Vec<_> = flags.into_iter().collect();
    if flags.len() + undeclared.len() > MAX_FLAGS {
        flags.truncate(MAX_FLAGS - 1 - undeclared.len());
        flags.push("truncated".into());
    }
    flags.extend(undeclared);
    flags.sort_unstable();
    Ok((executables, flags))
}

struct FallbackScan<'a> {
    remaining: usize,
    scanned: BTreeSet<(&'a str, Checksum)>,
}

impl<'a> FallbackScan<'a> {
    fn scan(
        &mut self,
        file: &ScanFile<'a>,
        powers: &Powers,
        digest: &Checksum,
        flags: &mut BTreeSet<String>,
    ) {
        if flags.len() > MAX_FLAGS || !self.scanned.insert((file.path, digest.clone())) {
            return;
        }
        let bytes = file.bytes.len();
        if bytes > MAX_INPUT_BYTES || bytes > self.remaining {
            flags.insert(file_not_read(file.path));
            return;
        }
        self.remaining -= bytes;
        for flag in scan_file(file, powers) {
            flags.insert(flag);
            if flags.len() > MAX_FLAGS {
                break;
            }
        }
    }
}

fn scan_files(entries: &[Entry]) -> impl Iterator<Item = ScanFile<'_>> {
    entries
        .iter()
        .filter(|entry| entry.kind != EntryKind::Symlink)
        .map(|entry| ScanFile {
            path: &entry.path,
            bytes: &entry.bytes,
        })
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
    fn identities(
        records: &[ExecutableRecord],
    ) -> BTreeSet<(ApprovalKind, &str, &Checksum, &Checksum)> {
        records
            .iter()
            .map(|part| (part.kind, part.id.as_str(), &part.digest, &part.powers))
            .collect()
    }
    identities(&latest.executables) != identities(executables)
}

/// Undeclared parts hold a first publish and any version whose undeclared flags
/// differ from those of the latest non-yanked version.
fn undeclared_changes(latest: Option<&PublishRecord>, flags: &[String]) -> bool {
    let undeclared = |flags: &[String]| {
        let mut found: Vec<String> = flags
            .iter()
            .filter(|flag| {
                flag.starts_with(UNDECLARED_CONTENT_FLAG) || is_undeclared_executable_flag(flag)
            })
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
