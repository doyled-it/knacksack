use std::{
    path::Path,
    time::{Duration, Instant},
};

use semver::Version;
use serde_json::{Value, json};

use crate::{
    ExitCode,
    author::{local_dependencies, package},
    commands::release::{git::Git, tag_name},
    git::Commit,
    output::{diagnostic::Diagnostic, sanitize::text, status::Status},
    registry::{PackageKey, Timestamp},
    source::{SourceId, normalize_subdir, valid_git_tag},
};

use super::{
    PostRequest, RegistryClient, RegistryConfig, Response, Transport,
    auth::{Proof, authenticate},
    transport::parse_url,
};

const RESPONSE_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Publish,
    Yank,
    Unyank,
}

impl Action {
    fn path(self) -> &'static str {
        match self {
            Self::Publish => "publish",
            Self::Yank => "yank",
            Self::Unyank => "unyank",
        }
    }
}

pub(crate) struct Outcome {
    pub status: Status,
    pub fields: Value,
}

pub(crate) fn prepare(override_tag: Option<&str>) -> Result<Value, Diagnostic> {
    let selected = package::select(None)?;
    local_dependencies::check_publish(&selected.root)?;
    if !selected.package.version.build.is_empty() {
        return Err(failure("registry versions cannot have build metadata")
            .help("use a package version without a +build suffix"));
    }
    let git = Git(&selected.root);
    let root = git.capture(
        &["rev-parse", "--show-toplevel"],
        "run this command in a Git package checkout",
    )?;
    let root = Path::new(&root);
    let tag = match override_tag {
        Some(tag) => tag.to_owned(),
        None => tag_name(&selected, root)?,
    };
    if !valid_git_tag(&tag) {
        return Err(failure("invalid publish tag").help("use a valid existing Git tag"));
    }
    let version = selected.package.version.to_string();
    if tag != version
        && tag.strip_prefix('v') != Some(&version)
        && tag
            .strip_prefix(&selected.package.name)
            .and_then(|rest| rest.strip_prefix("--v").or_else(|| rest.strip_prefix("-v")))
            != Some(&version)
    {
        return Err(failure("publish tag does not match the package version")
            .help(format!("use `ks release` to tag version {version}")));
    }
    let reference = format!("refs/tags/{tag}^{{commit}}");
    let commit = git
        .capture(
            &["rev-parse", "--verify", "--end-of-options", &reference],
            "run ks release to create the local package tag",
        )?
        .parse::<Commit>()
        .map_err(|_| failure("the publish tag did not resolve to a Git commit"))?;
    let url = git.capture(
        &["remote", "get-url", "origin"],
        "configure origin to point to this package's GitHub repository",
    )?;
    let repo = SourceId::parse_git_transport(&url)
        .ok()
        .and_then(|id| github_repo(&id).map(str::to_owned))
        .ok_or_else(|| {
            failure("origin must point to a GitHub repository")
                .help("set origin to a github.com HTTPS or SSH repository URL")
        })?;
    let resolve_path = |path: &Path| {
        path.canonicalize()
            .map_err(|_| failure("cannot resolve the package location"))
    };
    let package_root = resolve_path(&selected.root)?;
    let git_root = resolve_path(root)?;
    let relative = package_root
        .strip_prefix(git_root)
        .map_err(|_| failure("the package folder is outside the Git checkout"))?;
    let subdir = relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failure("registry package paths must use UTF-8"))?
        .join("/");
    let subdir = if subdir.is_empty() {
        None
    } else {
        Some(normalize_subdir(&subdir).map_err(|error| {
            failure("invalid registry package subdirectory").cause(error.to_string())
        })?)
    };
    Ok(json!({"repo": repo, "tag": tag, "commit": commit.to_string(), "subdir": subdir}))
}

pub(crate) fn owner_request(
    package: &str,
    version: &Version,
    reason: Option<&str>,
) -> Result<Value, Diagnostic> {
    let key = package.parse::<PackageKey>().map_err(|error| {
        failure("invalid registry package")
            .cause(error.to_string())
            .help("pass a full owner/name")
    })?;
    let client = RegistryClient::from_process()?;
    client.config().require_trusted_for_write()?;
    let file = client.package_file(&key)?.ok_or_else(|| {
        failure("registry package was not found")
            .cause(key.to_string())
            .help("check the name with `ks search`")
    })?;
    let record = &file
        .version(version)
        .ok_or_else(|| {
            failure("registry version was not found")
                .cause(format!("{key} {version}"))
                .help(format!("run `ks info {key}` to list its versions"))
        })?
        .record;
    let repo = record.source.repo();
    let repo = github_repo(&repo)
        .ok_or_else(|| failure("registry record does not name a GitHub repository"))?;
    Ok(json!({"key": key.to_string(), "version": version, "repo": repo, "reason": reason}))
}

fn github_repo(source: &SourceId) -> Option<&str> {
    let repo = source.as_str().strip_prefix("git+https://github.com/")?;
    let (owner, name) = repo.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/')).then_some(repo)
}

pub(crate) fn send(
    action: Action,
    request: &Value,
    notify: impl FnMut(&str, &str),
) -> Result<Outcome, Diagnostic> {
    let client = RegistryClient::from_process()?;
    send_with(&client, action, request, |config| {
        authenticate(config, notify)
    })
}

/// Send a write request. No credential is requested, minted or sent until this
/// run has fetched and verified the registry's keys and meta against the pinned
/// root keys, so a token can only reach a registry the user's roots vouch for.
pub(super) fn send_with<T: Transport>(
    client: &RegistryClient<T>,
    action: Action,
    request: &Value,
    authenticate: impl FnOnce(&RegistryConfig) -> Result<Proof, Diagnostic>,
) -> Result<Outcome, Diagnostic> {
    client.config().require_trusted_for_write()?;
    client.refresh()?;
    let proof = authenticate(client.config())?;
    submit(
        client.transport(),
        client.config().url(),
        action,
        request,
        &proof,
    )
}

fn submit(
    transport: &impl Transport,
    registry: &str,
    action: Action,
    request: &Value,
    proof: &Proof,
) -> Result<Outcome, Diagnostic> {
    let origin = parse_url(registry, false)
        .map_err(|_| failure("invalid registry origin"))?
        .origin();
    let url = format!("{registry}/v1/{}", action.path());
    let body = request.to_string();
    let mut req = PostRequest::new(
        &url,
        body.as_bytes(),
        RESPONSE_LIMIT,
        Instant::now() + Duration::from_secs(30),
    );
    req.credential_origin = Some(&origin);
    let bearer;
    match proof {
        Proof::Oidc { token, .. } => {
            bearer = format!("Bearer {token}");
            req.authorization = Some(&bearer);
        }
        Proof::Device { token, .. } => {
            req.github_token = Some(token);
        }
    }
    let invalid = || failure("the registry returned an invalid response");
    let response = transport.post(req).map_err(|_| {
        failure("could not complete the registry request")
            .help("check the registry URL in registry.toml and retry without a redirect")
    })?;
    let Response::Body { status, bytes, .. } = response else {
        return Err(invalid());
    };
    if bytes.len() > RESPONSE_LIMIT {
        return Err(invalid());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let field = |name: &str| value[name].as_str().ok_or_else(invalid);
    match (action, status, field("status")?) {
        (Action::Publish, 201, "published") => {
            let key = field("key")?.parse::<PackageKey>().map_err(|_| invalid())?;
            let version = field("version")?
                .parse::<Version>()
                .map_err(|_| invalid())?;
            let flags = value["flags"]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(|flag| {
                    flag.as_str()
                        .map(|flag| proof.redact(flag))
                        .ok_or_else(invalid)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let key = proof.redact(&key.to_string());
            let version = proof.redact(&version.to_string());
            let mut status = Status::new("Published").summary(format!("{key} {version}"));
            if !flags.is_empty() {
                let flags = flags
                    .iter()
                    .map(|flag| text(flag).into_owned())
                    .collect::<Vec<_>>();
                status = status.detail(format!("Flags: {}", flags.join(", ")));
            }
            Ok(Outcome {
                status,
                fields: json!({"action":"published","key":key,"version":version,"flags":flags}),
            })
        }
        (Action::Publish, 202, "held") => {
            let id = proof.redact(field("id")?);
            let release = field("release_at")?
                .parse::<Timestamp>()
                .map_err(|_| invalid())?;
            let release = proof.redact(&release.to_string());
            Ok(Outcome {
                status: Status::new("Held")
                    .summary(format!(
                        "{} {}",
                        text(request["repo"].as_str().unwrap_or("package")),
                        text(request["tag"].as_str().unwrap_or(""))
                    ))
                    .detail(format!("Release scheduled for {release}")),
                fields: json!({"action":"held","id":id,"release_at":release}),
            })
        }
        (Action::Yank | Action::Unyank, 200, "ok") => {
            let verb = if matches!(action, Action::Yank) {
                "Yanked"
            } else {
                "Unyanked"
            };
            Ok(Outcome {
                status: Status::new(verb),
                fields: json!({"action": action.path(), "key": request["key"], "version": request["version"]}),
            })
        }
        (_, _, "error") => Err(service_error(value["error"]["kind"].as_str(), status)),
        _ => Err(invalid()),
    }
}

fn service_error(kind: Option<&str>, status: u16) -> Diagnostic {
    let (headline, help) = match kind {
        Some("owner_too_new") => (
            "the repository owner is too new to publish",
            "retry after the registry's minimum account age",
        ),
        Some("workflow_mismatch") => (
            "the workflow does not match this package",
            "use the published package's pinned GitHub Actions workflow",
        ),
        Some("hold_already_exists") => (
            "the package version is already held",
            "wait for the scheduled registry release",
        ),
        Some("owner_action_limit" | "owner_publish_limit" | "global_publish_limit") => (
            "the registry rate limit was reached",
            "retry after the current quota window",
        ),
        Some("publish_disabled") => (
            "registry publishing is paused",
            "retry when the registry operator reopens writes",
        ),
        Some("invalid_tag" | "tag_commit_mismatch" | "tag_version_mismatch") => (
            "the Git tag does not match the package",
            "check the manifest version and publish the matching tag from origin",
        ),
        Some("malware_yank") => (
            "a malware yank cannot be reversed",
            "contact the registry operator",
        ),
        Some("admin_required") => (
            "you need admin access to this repository",
            "authorize with a GitHub account that is an admin of the package's repository",
        ),
        Some("invalid_credentials") => (
            "the registry did not accept the GitHub sign-in",
            "run the command again and authorize with the registry's GitHub app",
        ),
        Some("unknown_package") => (
            "the registry has no such package",
            "check the name with `ks search`, or publish the first version with `ks publish`",
        ),
        Some("unknown_version") => (
            "the registry has no such version of this package",
            "run `ks info <owner/name>` to list its versions",
        ),
        Some("version_already_published") => (
            "this version is already published",
            "bump the version in ks.toml, run `ks release`, and publish again",
        ),
        Some(
            "repo_identity_mismatch"
            | "package_identity_mismatch"
            | "publisher_repo_mismatch"
            | "oidc_publish_mismatch",
        ) => (
            "this repository does not match the package's recorded owner",
            "a repository transfer needs an operator; see the registry transfer policy",
        ),
        Some("name_unavailable") => (
            "the package name is not available",
            "choose a different package name in ks.toml",
        ),
        Some("commit_unreachable") => (
            "the registry could not read the tagged commit",
            "push the tag to origin and publish again",
        ),
        Some("invalid_text" | "invalid_description") => (
            "the package text was refused",
            "remove control characters and keep the description under 500 characters",
        ),
        Some("package_file_too_large" | "tarball_size") => (
            "the package is too large for the registry",
            "remove files from the package folder and publish again",
        ),
        other => {
            let cause = match other {
                Some(kind) => format!("HTTP {status}, error kind {kind}"),
                None => format!("HTTP {status}"),
            };
            return failure("the registry refused the request").cause(cause);
        }
    };
    failure(headline).help(help)
}

fn failure(headline: &str) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry_client::{
        GetRequest, Response, TransportError, test_support::FakeTransport,
    };

    #[test]
    fn service_error_kinds_each_name_a_next_step() {
        for kind in [
            "admin_required",
            "invalid_credentials",
            "unknown_package",
            "unknown_version",
            "version_already_published",
            "repo_identity_mismatch",
            "name_unavailable",
            "commit_unreachable",
            "invalid_text",
            "package_file_too_large",
        ] {
            let error = service_error(Some(kind), 403);
            assert_eq!(error.help.len(), 1, "{kind}");
            assert!(error.causes.is_empty(), "{kind}");
        }
        let unknown = service_error(Some("something_new"), 418);
        assert_eq!(unknown.causes, ["HTTP 418, error kind something_new"]);
        assert_eq!(service_error(None, 500).causes, ["HTTP 500"]);
    }

    #[test]
    fn mutation_responses_do_not_expose_the_credentials_even_when_reflected() {
        let base = "https://registry.example";
        let token = "credential-canary";
        let result = |status, body: Value| {
            let transport = FakeTransport {
                get: |_: GetRequest<'_>| -> Result<Response, TransportError> {
                    panic!("unexpected GET")
                },
                post: |req: PostRequest<'_>| {
                    assert_eq!(req.url, "https://registry.example/v1/publish");
                    assert_eq!(req.authorization, Some("Bearer credential-canary"));
                    assert_eq!(req.credential_origin, Some(base));
                    Ok(Response::Body {
                        status,
                        bytes: body.to_string().into_bytes(),
                        etag: None,
                    })
                },
            };
            submit(
                &transport,
                base,
                Action::Publish,
                &json!({"repo":"team/example"}),
                &Proof::oidc(token.into(), "runtime-canary".into()),
            )
        };
        let outcome = result(201, json!({"status":"published","key":"team/example","version":"1.0.0","flags":[token,"visible"]})).unwrap();
        assert_eq!(outcome.fields["flags"], json!(["[redacted]", "visible"]));
        let outcome = result(
            202,
            json!({"status":"held","id":token,"release_at":"2026-12-11T12:00:00Z"}),
        )
        .unwrap();
        assert_eq!(outcome.fields["id"], "[redacted]");
        let error = result(
            403,
            json!({"status":"error","error":{"kind":"workflow_mismatch","message":token}}),
        )
        .err()
        .unwrap();
        assert!(error.help[0].contains("workflow"));
        assert!(!format!("{error:?}").contains(token));
    }

    #[test]
    fn a_device_token_goes_to_the_registry_origin_as_a_github_token() {
        let base = "https://registry.example";
        let transport = FakeTransport {
            get: |_: GetRequest<'_>| -> Result<Response, TransportError> {
                panic!("unexpected GET")
            },
            post: |req: PostRequest<'_>| {
                assert_eq!(req.url, "https://registry.example/v1/yank");
                assert_eq!(req.authorization, None);
                assert_eq!(req.github_token, Some("device-canary"));
                assert_eq!(req.credential_origin, Some(base));
                Ok(Response::Body {
                    status: 200,
                    bytes: json!({"status":"ok"}).to_string().into_bytes(),
                    etag: None,
                })
            },
        };
        let proof = Proof::Device {
            token: "device-canary".into(),
            device_code: "code-canary".into(),
        };
        submit(
            &transport,
            base,
            Action::Yank,
            &json!({"key":"team/example"}),
            &proof,
        )
        .unwrap();
    }
}
