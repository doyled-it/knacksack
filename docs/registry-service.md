<!-- diataxis: reference -->

# Registry publish service

The publish service turns an author's request to publish a tag into a signed append to the static index defined in [registry-index.md](registry-index.md). This page describes what the service checks, what it writes, its configuration, and the steps an operator must take before it can run. The service lives in `crates/registry-service` and the Cloudflare adapter lives in `crates/registry-worker`.

## Design target

The service is built as a Rust library behind four traits: `GitHub`, `Store`, `State` and `Signer` (with a `Clock`). A platform adapter implements the traits. The intended platform is Cloudflare Workers with R2 for the static files and one Durable Object that serialises writes. That choice needs the Workers Paid plan, about 5 US dollars a month, because verification hashes a tarball and the free plan allows 10 ms of CPU per request. The same library runs as a plain native binary on a small host, using the in-memory or a file-backed store, if the platform choice changes. The Worker serves public index reads, including `GET` and `HEAD /v1/keys.json`, directly from R2. The Durable Object handles index mutations and maintenance.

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
7. The service discovers hooks, MCP servers, language servers, monitors, modules and command settings using the [executable-parts rule](executable-parts.md). A part with a matching powers table produces an `executables` entry when at least one supported agent runs it. An invalid loader or definition returns `422` with `invalid_executable`. A powers table that names a missing part or a part no supported agent runs returns `422` with `unknown_executable`.
8. A first publish passes the name rules and comes from an account at least `min_account_age_days` old (14 by default).
9. The static scan runs and its flags go to `checks.flagged`. The undeclared executable flags can hold a publish (see Holds).

### Name rules

Reserved names such as `ks`, `knacksack` and `registry` are refused, as are names in `protected_names` for other owners. Within one owner, two names with the same skeleton (the name without `-`, `_` and `.`) are refused. Across owners, a new name is refused when its skeleton, or its confusable-folded skeleton (`0` as `o`, `1` and `i` as `l`, `rn` as `m`, `vv` as `w`), equals an existing package's, or is one edit away for skeletons of five or more characters. The error names the existing package. The operator allowlist `allowed_lookalikes` lets a name through.

### Static scan

The service reads shell, Python, JavaScript and TypeScript reached from supported executable parts. It shares file readings across the package and checks each part against its own powers table. It uses empty powers for undeclared parts. The line scanner still checks unsupported languages and selected files with no launch to interpret.

The `network`, `fs-write`, `env`, `exec` and `fs-read` flags give the path and line of an observation. The service adds `unfollowed: <part id>` when it cannot finish following a part, such as when it encounters an unfamiliar program or package, cannot read a file, or reaches a reading limit. The fallback adds `file-not-read: <path>` for unsupported files and files it skips at its input limit.

The reader's input limits are 4 MiB per file, 4 MiB per part and 16 MiB per package. The line scanner has its own 4 MiB per file and 16 MiB per publish limits. The archive limits apply separately. Scan findings are advisory. The service uses executable records and undeclared flags for the hold rules below.

For every part that at least one supported agent runs and that lacks a matching table in `ks.toml`, the service adds its ID to the corresponding flag. The prefixes are `undeclared hooks: `, `undeclared mcp: `, `undeclared lsp: `, `undeclared monitors: `, `undeclared modules: ` and `undeclared settings: `. Skill and command frontmatter hooks use the hook flag. Hooks ignored by all supported agents produce no flag. Each flag lists the IDs in sorted order, separated by a comma and a space (`, `). IDs may themselves contain commas. The `undeclared content: sha256:<hex>` flag detects changes even if the displayed list looks the same. The service computes it by hashing the concatenated raw 32-byte part digests in sorted order. It keeps these flags when the flag list is cut at 200. `ks info` shows the content digest with `-v`, and `--json` includes it.

### Holds

The service holds a first publish with any part that a supported agent runs for `hold_hours` (24 by default). It also holds a version when the set of declared `(kind, id, digest, powers)` records or the set of undeclared flags differs from the latest non-yanked version by publish time. Changing a definition changes its part digest even when its ID stays the same. A shared code change affects every part digest. A version-only change in a plugin manifest leaves the part digests intact.

The response is `202` with the release time. An operator can reject a hold. When the time passes, a scheduled call to `release_due_holds` re-checks the identity, the workflow pin and the default branch, and appends the line, setting `published_at` at that moment. A hold that still fails after `hold_max_age_days` (7 by default) is dropped with the reason recorded.

## What the service writes

For each change the service writes, in this order: the package file, the short-name hint, `v1/snapshot.json`, and `v1/meta.json`. Writes are conditional on the stored version of each file, so two writers cannot overwrite each other, and one retry follows a conflict. `meta.json` carries a new serial, a `generated_at`, an `expires_at` of `meta_ttl_hours` (48 by default) and the new snapshot digest, signed by an online key. The daily job at 04:00 UTC renews the signature and backs up workflow pins and holds. It counts and skips undecodable state records. The hourly job at minute 17 releases due holds, refreshes the GitHub OIDC keys, sweeps expired private records, and retries resigning when metadata is missing or more than 24 hours old. The writer stops accepting OIDC keys after 24 hours without a successful refresh. The public status page names the first condition that needs attention and shows the last successful maintenance runs. Missing cron successes need attention once the signed metadata is more than two hours old. A writer that has run for over an hour without refreshing OIDC keys also needs attention. Each failure shows its job, kind and age. A successful resign clears a daily resign failure, including when the hourly job retries it. Other failures clear when their job succeeds. The mirror job drives alerts.

When the writer opens, and on request, it lists the index files, recomputes the snapshot, and compares it with the stored snapshot and meta. A mismatch freezes the writer: every write returns `503` until an operator runs `unfreeze`. The service refuses to sign when `v1/keys.json` is missing or does not list the signing key as valid now. When `root_keys` is configured, it also refuses to sign unless `keys.json` carries a valid, unexpired signature from one of those root keys.

## Operator actions

Operator requests are signed. The message is `knacksack-operator-v1`, the `deployment_id`, the action, `issued_at`, a nonce and the SHA-256 of the body, each on its own line, so a request signed for another deployment is refused. The service checks Ed25519 signatures against `operator_keys`, requires distinct keys, accepts `issued_at` within ten minutes, and rejects a reused nonce. `malware-yank`, `delist`, `reject-hold`, `clear-pin` and `unfreeze` need one signature. `transfer` and `redact` need `transfer_threshold` signatures. The threshold is never below 2, whatever the configuration says. No password or bearer secret exists. Signatures are checked before the writer is locked. Nonces and token ids live in the state store; the adapter must persist them, or a restart inside the ten minute window allows a replay.

`redact` takes `{path, replacement}`. The replacement must keep the same line types in the same order, the same identity, and for each publish line the same version, source, commit, checksum, tag and `published_at`. Only free text (descriptions, reasons, flags) may change. The service compares every other field, including yank kinds and times.

## Configuration

`ServiceConfig` loads from TOML. Every field has a default and unknown fields are errors.

| Field | Default | Meaning |
| --- | --- | --- |
| `oidc_audience` | `knacksack-registry` | Required `aud` of OIDC tokens. |
| `hold_hours` | 24 | Hold for first publishes with executable parts and for changes to declared records or undeclared flags. |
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

Use the [key custody and ceremony reference](registry-keys.md) for key setup and rotation.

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
- [ ] Verify that the sandbox and client use the shared executable-parts rule.
- [ ] Review the hold period, the account age, the daily limits and the name policy before launch.
- [ ] Schedule the daily `resign` and the hourly `release_due_holds`, and [set up the public registry mirror](registry-mirror.md) to alert on a frozen writer and a `meta.json` close to expiry.
- [ ] Write the incident plan for a leaked online key: revoke it in `keys.json`, re-sign the index and tell clients.

## Open items

- Production credentials, routes and mirror alerts still need to be configured.
- The service needs one writer for each store.
