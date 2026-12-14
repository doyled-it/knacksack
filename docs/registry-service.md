<!-- diataxis: reference -->

# Registry publish service

The publish service turns an author's request to publish a tag into a signed append to the static index defined in [registry-index.md](registry-index.md). This page describes what the service checks, what it writes, its configuration, and the steps an operator must take before it can run. The code lives in `crates/registry-service` and runs only under test today. Nothing in this repository deploys it.

## Design target

The service is built as a Rust library behind four traits: `GitHub`, `Store`, `State` and `Signer` (with a `Clock`). A platform adapter implements the traits. The intended platform is Cloudflare Workers with R2 for the static files and one Durable Object that serialises writes. That choice needs the Workers Paid plan, about 5 US dollars a month, because verification hashes a tarball and the free plan allows 10 ms of CPU per request. The same library runs as a plain native binary on a small host, using the in-memory or a file-backed store, if the platform choice changes. The adapter and the platform configuration are not part of this repository yet.

## Endpoints

Handlers take a request (method, path, headers, body) and return a status, headers and a JSON body. An unknown path returns `404` and a wrong method on a known path returns `405`. A busy writer returns `503` with kind `service_busy` and a `retry_after_secs` hint. Errors have the form `{"status":"error","error":{"kind":"...","message":"..."}}`. The service never echoes a token.

| Endpoint | Caller | Effect |
| --- | --- | --- |
| `POST /v1/publish` | Package owner | Verify a tag and append a `publish` line, or hold it. Body: `repo`, `tag`, `commit`, optional `subdir`. |
| `POST /v1/yank` | Package owner | Append a `yank` line of kind `yank`. |
| `POST /v1/unyank` | Package owner | Append an `unyank` line. Refused after a `malware` yank. |
| `POST /v1/operator/<action>` | Operator | `malware-yank`, `delist`, `redact`, `transfer`, `reject-hold`, `clear-pin`, `unfreeze`. |
| `GET /v1/health` | Anyone | Liveness, whether the writer is frozen, and the last consistency result. |
| `GET /v1/keys.json` | Anyone | The list of online signing keys, as uploaded by the operator. |

## Proving ownership

Owners prove control of the repository in one of two ways. Both yield the lowercase owner login, the numeric owner id and repository id, and the repository name.

GitHub Actions OIDC (trusted publishing), sent as `Authorization: Bearer <token>`:

- RS256 only, checked against GitHub's published key set. Other algorithms, `crit` headers and unencoded payloads are refused.
- `iss` is the GitHub Actions issuer and `aud` is the configured audience.
- `exp`, `nbf` and `iat` are checked, and the token must be no older than `token_max_age_secs` (600 by default).
- `event_name` is `push`, `release` or `workflow_dispatch`. A `pull_request` token is refused.
- `ref` is `refs/tags/<tag>`, `sha` equals the requested commit, and the claims name the repository and owner ids.
- `job_workflow_ref` is pinned on a package's first publish, without its `@<ref>` suffix, and every later OIDC publish must come from the same workflow file. The pin is stored only after the publish or hold is stored. Device-flow publishes do not use or create a pin, because they prove repository admin. Only an operator can change the pin, with `clear-pin` or `transfer`. Rejecting a first hold, or letting it expire, removes the pin that hold stored.
- A `jti` is accepted once. The service claims it as soon as the token verifies, before it spends quota or calls GitHub, so a token is single use even when the request later fails and a replayed token costs nothing. An author whose request failed mints a new token.

GitHub device flow, sent as `X-GitHub-Token`: the user token must belong to the registry's OAuth app and have admin permission on the repository. The service uses the token for the checks and never stores or logs it. An OIDC token needs only the right to push a tag and run the pinned workflow, so a yank by OIDC is weaker proof than a yank by device flow.

If the package already exists, the owner id and repository id must equal the latest recorded ids. A recycled login or a transferred repository is refused until an operator writes a `transfer` line. A `transfer` changes the ids and not the owner login in the key, so a repository that moves to an owner with a different login needs a new package under the new owner. Only public repositories are supported.

## What a publish checks

All of these must pass. Nothing is written otherwise.

1. The kill switch is off, and the per-owner, new-owner and global daily limits are not exceeded. These checks run before any GitHub call. A new owner is one with no package in the index and no pending hold. The service refunds the slot when the publish is rejected before anything is written. Counters use fixed daily windows.
2. The tag resolves to the requested commit (annotated tags are peeled), and the commit is on the default branch (`identical` or `behind` in a compare).
3. The tarball at the commit reads within the limits: 20 MiB compressed, 50 MiB inflated, 5000 entries, 255-byte names, depth 16. Hard links, devices, `..`, absolute paths, invalid UTF-8, case-folded duplicates and symlinks that leave the package are refused.
4. The package folder's tree checksum, computed with the same code as the client, is the recorded `checksum`.
5. `ks.toml` is valid, `[package].name` equals the registry name, and `[package].version` equals the tag after removing `v`, or the `<name>-v` or `<name>--v` prefix. The version has no build metadata and is not already published.
6. Every dependency has a canonical `git+` source.
7. The executable parts and the declared powers produce the `executables` list.
8. A first publish passes the name rules and comes from an account at least `min_account_age_days` old (14 by default).
9. The static scan runs and its flags go to `checks.flagged`. A flag never rejects a publish; the undeclared hook and MCP flags can hold it (see Holds).

### Name rules

Reserved names such as `ks`, `knacksack` and `registry` are refused, as are names in `protected_names` for other owners. Within one owner, two names with the same skeleton (the name without `-`, `_` and `.`) are refused. Across owners, a new name is refused when its skeleton, or its confusable-folded skeleton (`0` as `o`, `1` and `i` as `l`, `rn` as `m`, `vv` as `w`), equals an existing package's, or is one edit away for skeletons of five or more characters. The error names the existing package. The operator allowlist `allowed_lookalikes` lets a name through.

### Static scan

The scan reads scripts that hooks and servers can run and flags network use with no `net` declared, writes outside `fs.write`, secret-looking environment reads with no `env`, programs outside `exec`, and decode-and-execute patterns. It also flags hook and MCP files that agents load (`hooks/hooks.json`, `.mcp.json`, `.codex-mcp.json`, and `hooks` or `mcpServers` in a plugin manifest) when `ks.toml` declares no `[hooks.*]` or `[mcp.*]` table of that kind, naming the files, for example `undeclared hooks: hooks/hooks.json`. A file counts only when the installer would load a hook or server from it (a BOM is allowed, an empty `{}` is not), and the file names come from the installer. The check is per kind and not per hook, because the provisional selector keys on table names; the executable-parts issue (#17) owns the finer match. These flags are kept when the flag list is cut at 200. It is a heuristic and a second net. The declared and enforced powers, applied by the sandbox on the user's machine, are the control.

### Holds

A first publish that carries hooks or servers, and any version whose executables differ from those of the latest non-yanked version by publish time, is held for `hold_hours` (24 by default) before the service appends it. Hook and MCP files that `ks.toml` declares no table for are held the same way: a first publish that gets an `undeclared hooks` or `undeclared mcp` flag, and any version whose set of those flags differs from the latest non-yanked version's, so leaving the table out does not skip the hold. The service also records an `undeclared content: sha256:<hex>` flag (`ks info` shows it only with `-v`, and `--json` keeps it). It is a digest of the part of each such file that loads hooks or servers (a plugin manifest's version number is not part of it), of any file a plugin manifest names for them (matched without regard to case, because an installer can resolve the name that way), and of the executable parts under the provisional selection rule (`hooks/`, `bin/`, `scripts/`, `mcp/` and executable files), which is what a declared hook is held on. A version that keeps a file name and changes what it loads or runs is a difference too. The comparison reads the flags recorded on the previous version, so a version published before these flags existed, or before the content flag, differs once and is held once. A declared table is held on the executable parts only, so a package that declares one and loads its hooks from a plugin manifest or `.mcp.json` is not held when those change; the executable-parts issue (#17) owns that gap. A version that drops all its undeclared files is also a difference and is held. The response is `202` with the release time. An operator can reject a hold. When the time passes, a scheduled call to `release_due_holds` re-checks the identity, the workflow pin and the default branch, and appends the line, setting `published_at` at that moment. A hold that still fails after `hold_max_age_days` (7 by default) is dropped with the reason recorded.

## What the service writes

For each change the service writes, in this order: the package file, the short-name hint, `v1/snapshot.json`, and `v1/meta.json`. Writes are conditional on the stored version of each file, so two writers cannot overwrite each other, and one retry follows a conflict. `meta.json` carries a new serial, a `generated_at`, an `expires_at` of `meta_ttl_hours` (48 by default) and the new snapshot digest, signed by an online key. A scheduled `resign` call renews it daily so it never expires.

When the writer opens, and on request, it lists the index files, recomputes the snapshot, and compares it with the stored snapshot and meta. A mismatch freezes the writer: every write returns `503` until an operator runs `unfreeze`. The service refuses to sign when `v1/keys.json` is missing or does not list the signing key as valid now. When `root_keys` is configured, it also refuses to sign unless `keys.json` carries a valid, unexpired signature from one of those root keys.

## Operator actions

Operator requests are signed. The message is `knacksack-operator-v1`, the `deployment_id`, the action, `issued_at`, a nonce and the SHA-256 of the body, each on its own line, so a request signed for another deployment is refused. The service checks Ed25519 signatures against `operator_keys`, requires distinct keys, accepts `issued_at` within ten minutes, and rejects a reused nonce. `malware-yank`, `delist`, `reject-hold`, `clear-pin` and `unfreeze` need one signature. `transfer` and `redact` need `transfer_threshold` signatures. The threshold is never below 2, whatever the configuration says. No password or bearer secret exists. Signatures are checked before the writer is locked. Nonces and token ids live in the state store; the adapter must persist them, or a restart inside the ten minute window allows a replay.

`redact` takes `{path, replacement}`. The replacement must keep the same line types in the same order, the same identity, and for each publish line the same version, source, commit, checksum, tag and `published_at`. Only free text (descriptions, reasons, flags) may change. The service compares every other field, including yank kinds and times.

## Configuration

`ServiceConfig` loads from TOML. Every field has a default and unknown fields are errors.

| Field | Default | Meaning |
| --- | --- | --- |
| `oidc_audience` | `knacksack-registry` | Required `aud` of OIDC tokens. |
| `hold_hours` | 24 | Hold for first publishes with executables or undeclared hook and MCP files, and for changes to either. |
| `min_account_age_days` | 14 | Minimum age of the owner account for a first publish. |
| `publishes_per_owner_per_day` | 20 | Daily publish limit for an owner. |
| `publishes_per_new_owner_per_day` | 5 | Daily limit for an owner with no package and no hold. |
| `global_daily_publishes` | 500 | Daily limit across the registry. |
| `kill_switch` | false | Refuse publishes, holds' release, and owner yank and unyank. Operator actions and `resign` still run. |
| `owner_actions_per_day` | 50 | Daily yank and unyank limit for an owner. |
| `max_package_file_bytes` | 1 MiB | Largest package file. Publishes and owner yanks stop 8 KiB short of it so that operator takedown events always fit. |
| `hold_max_age_days` | 7 | Days after its release time that a hold may keep failing before it is dropped. |
| `clock_skew_secs` | 60 | Allowed clock skew for `iat` and `nbf`. |
| `deployment_id` | `production` | Bound into operator signatures. |
| `root_keys` | none | Root public keys used to verify `keys.json`. |
| `token_max_age_secs` | 600 | Maximum OIDC token age. |
| `meta_ttl_hours` | 48 | Lifetime of a signed `meta.json`. |
| `reserved_names`, `protected_names`, `allowed_lookalikes` | built-in lists | Name policy. |
| `operator_keys`, `transfer_threshold` | none, 2 | Operator public keys and the transfer threshold. |
| `limits.*` | see above | Tarball limits. |

## Takedown procedure

1. Receive the report at the abuse contact.
2. For a malicious version, sign and send `malware-yank` for the version. The service re-signs at once. Clients that fetch a fresh `meta.json` refuse the version in `--locked` installs.
3. For a malicious package, send `delist` as well. The package leaves short-name resolution and search, and a full `owner/name` still resolves with a warning.
4. For a name taken by an unrelated account, or a recycled login, send `transfer` with two signatures after checking the evidence.
5. Only for secrets or a legal demand, send `redact` to replace a package file. The service refreshes the snapshot, so clients accept the rewrite. Record why in the abuse log.
6. Tell the author through the repository or the abuse contact.

## Operator checklist

These steps need a person with accounts and authority. None is done in this repository.

- [ ] Choose the hosting platform and open the account. Plan: Cloudflare Workers Paid, about 5 US dollars a month, with R2 and one Durable Object. Set a spending alert and know where the kill switch is.
- [ ] Decide custody of the root signing key. It stays offline, signs only `keys.json`, and its public half is pinned in the client. Decide who holds the backup.
- [ ] Generate the online signing key and put it in the platform's secret store. Sign `keys.json` with the root key, with a short `not_after`, and upload it.
- [ ] Write the rotation procedure. Online key: publish a new `keys.json` and retire the old key at its `not_after`. Root key: ship a client release that pins both keys, then switch.
- [ ] Generate at least two operator keys, keep the second offline, and put the public keys in `operator_keys`.
- [ ] Create the GitHub OAuth app for device flow and record its client id. Decide the OIDC audience string and tell authors.
- [ ] Choose the domain, create the DNS records and the TLS certificate, and decide the index base URL the client pins.
- [ ] Publish an abuse contact and a security contact, and decide the response times.
- [ ] Mirror each signed `meta.json` somewhere outside the hosting account, so a compromised account cannot rewrite history unnoticed.
- [ ] Review the provisional rule that selects executable parts, and agree it with the sandbox and client work.
- [ ] Review the hold period, the account age, the daily limits and the name policy before launch.
- [ ] Schedule the daily `resign` and the hourly `release_due_holds`, and set an alert for a frozen writer and for a `meta.json` close to expiry.
- [ ] Write the incident plan for a leaked online key: revoke it in `keys.json`, re-sign the index and tell clients.

## Open items

- Executable selection is provisional. The rule is `knacksack_index::executable`, with vectors in [executable-parts.md](executable-parts.md). The sandbox and the client must call the same function. The powers work (issue #17) owns the final rule.
- The platform adapter and the deployment configuration are not written.
- The service needs one writer for each store.
