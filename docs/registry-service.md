<!-- diataxis: reference -->

# Registry publish service

The publish service verifies tagged releases and appends signed records to the [static index](registry-index.md).

- Rust library: `crates/registry-service`.
- Cloudflare adapter: `crates/registry-worker`.

## Design target

- A platform adapter implements the library's `GitHub`, `Store`, `State`, and `Signer` traits and supplies a `Clock`.
- Cloudflare Workers serve index reads from R2, including `GET` and `HEAD /v1/keys.json`.
- One Durable Object serializes mutations and runs maintenance.
- Tarball hashing exceeds the free plan's 10 ms CPU limit per request.
- The deployment targets Workers Paid (about USD 5 per month).
- The library also runs natively on a small host with an in-memory or file-backed store.

## Endpoints

Handlers take a method, path, headers, and body, and return a status, headers, and JSON body.

| Case | Response |
| --- | --- |
| Unknown path | HTTP 404. |
| Wrong method on a known path | HTTP 405. |
| Busy writer | HTTP 503 with kind `service_busy` and a `retry_after_secs` hint. |

> [!WARNING]
> The service never echoes a token.

Errors use this JSON shape:

```json
{
  "status": "error",
  "error": {
    "kind": "...",
    "message": "..."
  }
}
```

| Endpoint | Caller | Effect |
| --- | --- | --- |
| `POST /v1/publish` | Package owner | Verify a tag and append a `publish` line, or hold it. Body: `repo`, `tag`, `commit`, optional `subdir`. |
| `POST /v1/yank` | Package owner | Append a `yank` line of kind `yank`. |
| `POST /v1/unyank` | Package owner | Append an `unyank` line. Refused after a `malware` yank. |
| `POST /v1/operator/<action>` | Operator | `malware-yank`, `delist`, `redact`, `transfer`, `reject-hold`, `clear-pin`, `unfreeze`. |
| `GET /v1/health` | Anyone | Hosted health returns the frozen and paused states, the first attention reason, the latest unresolved cron failure, and hours since the last successful resign. It returns HTTP 503 when the status needs attention. |
| `GET /v1/keys.json` | Anyone | The list of online signing keys, as uploaded by the operator. |

## Proving ownership

Both authentication methods yield the lowercase owner login, numeric owner ID, numeric repository ID, and repository name.

**GitHub Actions OIDC (trusted publishing)**

- Send the token as `Authorization: Bearer <token>`.
- Verification uses GitHub's published key set.
- The service refuses algorithms other than RS256, `crit` headers, and unencoded payloads.

| Claim | Requirement |
| --- | --- |
| `iss` | GitHub Actions issuer. |
| `aud` | Configured audience. |
| `exp`, `nbf`, `iat` | Checked together. Token age must be within `token_max_age_secs`, 600 seconds by default. |
| `event_name` | `push`, `release`, or `workflow_dispatch`. The service refuses `pull_request` tokens. |
| `ref` | `refs/tags/<tag>`. |
| `sha` | Requested commit. |
| Repository and owner IDs | The claims must identify both. |
| `job_workflow_ref` | The first OIDC publish pins the workflow without its `@<ref>` suffix. Later OIDC publishes must use the same workflow file. |
| `jti` | Single use, even if the request later fails. |

- The service saves a workflow pin only after storing the publish or hold.
- Only an operator can change the pin, using `clear-pin` or `transfer`.
- **First hold rejected or expired.** The service removes the pin stored by that hold.
- The service claims the `jti` after verification, before spending quota or calling GitHub.
- Replaying the token costs no quota.
- **Request failed.** Mint a new token.

**GitHub device flow**

- Send the user token as `X-GitHub-Token`.
- The token must belong to the registry's OAuth app.
- The token must have admin permission on the repository.
- The service uses the token for its checks.
- Device-flow publishes prove repository admin and neither use nor create workflow pins.
- For an OIDC yank, the caller only needs to push a tag and run the pinned workflow.
- An OIDC yank is weaker proof of ownership than a device-flow yank.

> [!WARNING]
> The service never stores or logs the device-flow token.

**Repository identity**

| Case | Requirement or result |
| --- | --- |
| Existing package | Owner and repository IDs must match the latest recorded IDs. |
| Recycled login or transferred repository | Refused until an operator writes a `transfer` line. |
| Repository moves to a different owner login | Publish under a new package key. `transfer` changes the IDs and preserves the owner login in the key. |
| Non-public repository | Unsupported. |

## What a publish checks

Every required check must pass before the service writes a publish or hold.

1. Check that the kill switch is off.
2. Check the per-owner, new-owner, and global daily limits before calling GitHub.
3. Resolve the tag to the requested commit, peeling an annotated tag.
4. Check that the commit is on the default branch (`identical` or `behind` in a compare).
5. Read the tarball within the configured limits.
6. Compute the package folder checksum with the client code and record it as `checksum`.
7. Validate `ks.toml` and its package identity.
8. Require a canonical `git+` source for every dependency.
9. Discover executable parts using the [executable-parts rule](executable-parts.md).
10. On a first publish, apply the name rules and minimum account age.
11. Run the static scan and record its flags in `checks.flagged`.

**Quotas**

- Both the kill switch and quota checks run before any GitHub call.
- A new owner has no package in the index and no pending hold.
- Counters use fixed daily windows.
- The service refunds the slot when it rejects the publish before writing anything.

- See [configuration](#configuration) for the tarball limits.

**Rejected entries**

- Hard links.
- Devices.
- `..` paths.
- Absolute paths.
- Invalid UTF-8.
- Case-folded duplicates.
- Symlinks that leave the package.

| Manifest field | Requirement |
| --- | --- |
| `[package].name` | Equals the registry name. |
| `[package].version` | Equals the tag after removing `v`, `<name>-v`, or `<name>--v`. Must omit build metadata and must be unpublished. |

**Executable types**

- Hooks.
- MCP servers.
- Language servers.
- Monitors.
- Modules.
- Command settings.

| Executable case | Result |
| --- | --- |
| Matching powers table and at least one supported agent runs the part | Produces an `executables` entry. |
| Invalid loader or definition | HTTP 422 with `invalid_executable`. |
| Powers table names a missing part or one no supported agent runs | HTTP 422 with `unknown_executable`. |

- A first publish requires an account at least `min_account_age_days` old.
- Undeclared executable flags can [hold a publish](#holds).

### Name rules

| Case | Result |
| --- | --- |
| Built-in reserved name such as `ks`, `knacksack`, or `registry` | Refused. |
| `protected_names` entry for another owner | Refused. |
| Same owner and same skeleton | Refused. A skeleton removes `-`, `_`, and `.`. |
| Different owners and equal skeletons or confusable-folded skeletons | Refused. |
| Different owners and skeletons of at least five characters one edit apart | Refused. |
| Name admitted by `allowed_lookalikes` | Allowed through the lookalike check. |

- The lookalike error names the existing package.

| Confusable text | Folds to |
| --- | --- |
| `0` | `o` |
| `1` or `i` | `l` |
| `rn` | `m` |
| `vv` | `w` |

### Static scan

The service reads code reached from executable parts that supported agents run.

- The reader supports shell, Python, JavaScript, and TypeScript.
- It shares file readings across the package.
- It checks each part against its own powers table.
- It uses empty powers for undeclared parts.
- The line scanner still checks unsupported languages and selected files with no launch to interpret.
- Scan findings are advisory.
- Hold decisions use executable records and undeclared flags.

| Flag | Evidence |
| --- | --- |
| `network` | Observation path and line. |
| `fs-write` | Observation path and line. |
| `env` | Observation path and line. |
| `exec` | Observation path and line. |
| `fs-read` | Observation path and line. |
| `unfollowed: <part id>` | The reader could not finish a part. Causes include unknown programs or packages, unreadable files, and reading limits. |
| `file-not-read: <path>` | The line scanner skipped an unsupported file or hit its input limit. |

| Input limit | Reader | Line scanner |
| --- | --- | --- |
| Per file | 4 MiB | 4 MiB |
| Per part | 4 MiB | None |
| Combined | 16 MiB per package | 16 MiB per publish |

- Archive limits apply separately.

**Undeclared executables**

- Flag runnable parts that lack a matching `ks.toml` table when at least one supported agent runs them.
- Hooks ignored by all supported agents produce no flag.
- Each flag sorts its part IDs and joins them with a comma and a space (`, `).
- Part IDs may contain commas.
- `undeclared content: sha256:<hex>` detects changes even if the displayed IDs stay the same.
- The service hashes the concatenated raw 32-byte part digests in sorted order.
- The service keeps the undeclared flags when truncating the flag list at 200.
- `ks info -v` shows the content digest.
- `ks info --json` includes the content digest.

| Kind | Prefix |
| --- | --- |
| Hooks, including skill and command frontmatter | `undeclared hooks: ` |
| MCP servers | `undeclared mcp: ` |
| Language servers | `undeclared lsp: ` |
| Monitors | `undeclared monitors: ` |
| Modules | `undeclared modules: ` |
| Command settings | `undeclared settings: ` |

### Holds

| Case | Result |
| --- | --- |
| First publish with a part that a supported agent runs | Hold for `hold_hours`. |
| Set of declared `(kind, id, digest, powers)` records changes | Hold against the latest non-yanked version by publish time. |
| Set of undeclared flags changes | Hold against the latest non-yanked version by publish time. |
| Part definition changes | Changes its digest even when its ID stays the same. |
| Shared code changes | Changes every part digest. |
| Only the plugin manifest version changes | Preserves the part digests. |

- A held publish returns HTTP 202 with its release time.
- An operator can reject a hold.
- When a hold is due, scheduled `release_due_holds` rechecks identity, workflow pin, and default branch.
- On release it appends the line and sets `published_at` at the time of the write.
- The service drops a hold that still fails after `hold_max_age_days` and records the reason.

## What the service writes

The service writes these files in order for each change.

1. Package file.
2. Short-name hint.
3. `v1/snapshot.json`.
4. `v1/meta.json`.

- Each write is conditional on the stored version, so two writers cannot overwrite each other.
- The service retries once after a conflict.
- An online key signs the new `meta.json`.

| Metadata field | Value for each write |
| --- | --- |
| Serial | New serial. |
| `generated_at` | Generation time. |
| `expires_at` | Expires after `meta_ttl_hours`. |
| Snapshot digest | Digest of the new snapshot. |

| Schedule | Job |
| --- | --- |
| Daily at 04:00 UTC | Renew the signature. Back up workflow pins and holds. Count and skip undecodable state records. |
| Hourly at minute 17 | Release due holds. Refresh GitHub OIDC keys. Sweep expired private records. Retry re-signing when metadata is missing or over 24 hours old. |

**Health and consistency**

- The writer stops accepting OIDC keys after 24 hours without a successful refresh.
- The public status page names the first condition that needs attention.
- It shows the last successful maintenance runs.
- **Signed metadata older than two hours.** Missing cron successes require attention.
- **Writer ran over an hour without refreshing OIDC keys.** The status needs attention.
- Each cron failure shows its job, kind, and age.
- A successful re-sign clears a daily re-sign failure, including when the hourly job retries it.
- Other failures clear when their own job succeeds.
- The mirror job drives alerts.
- When the writer opens or receives a consistency request, it lists the index files.
- It recomputes the snapshot and compares it with the stored snapshot and metadata.
- **Mismatch.** The writer freezes and returns HTTP 503 for writes until an operator runs `unfreeze`.

| Signing case | Requirement |
| --- | --- |
| `v1/keys.json` missing | Refuses to sign. |
| `v1/keys.json` does not list the signer as currently valid | Refuses to sign. |
| `root_keys` configured | Requires a valid, unexpired signature on `keys.json` from one configured root. |

## Operator actions

The service verifies signed operator requests before it locks the writer.

**Signed message fields, one per line**

1. `knacksack-operator-v1`
2. `deployment_id`
3. Action name
4. `issued_at`
5. Nonce
6. Body SHA-256

- The service rejects requests signed for another deployment.
- It verifies Ed25519 signatures against `operator_keys`.
- Signatures must use distinct keys.
- The service accepts `issued_at` within ten minutes.
- It rejects reused nonces.
- Operator requests use no password or bearer secret.
- Nonces and token IDs live in the state store.

> [!WARNING]
> The adapter must persist nonces and token IDs. A restart within the ten-minute window otherwise allows a replay.

| Action | Required signatures |
| --- | --- |
| `malware-yank` | 1 |
| `delist` | 1 |
| `reject-hold` | 1 |
| `clear-pin` | 1 |
| `unfreeze` | 1 |
| `transfer` | `transfer_threshold`, never below 2. |
| `redact` | `transfer_threshold`, never below 2. |

**Redaction**

| Body field | Value |
| --- | --- |
| `path` | Indexed package file. |
| `replacement` | Complete replacement JSONL text. |

- Preserve the line types and their order.
- Preserve the package identity.
- Preserve each publish line's version, source, commit, checksum, tag, and `published_at`.
- Preserve all other non-text fields, including yank kinds and times.
- Only descriptions, reasons, and flags may change.

## Configuration


`ServiceConfig` loads from TOML.

- Every field has a default.
- Unknown fields are errors.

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
| `reserved_names` | Empty | Additional reserved package names. Built-in reservations still apply. |
| `protected_names` | Empty | Names protected for specific owners. |
| `allowed_lookalikes` | Empty | Name lookalike exceptions. |
| `operator_keys` | None | Operator public keys. |
| `transfer_threshold` | 2 | Required signatures for transfer and redaction. |
| `limits.max_tarball_bytes` | 20 MiB | Maximum compressed tarball size. |
| `limits.max_inflated_bytes` | 50 MiB | Maximum inflated tarball size. |
| `limits.max_entries` | 5,000 | Maximum entries. |
| `limits.max_name_bytes` | 255 | Maximum bytes per name. |
| `limits.max_depth` | 16 | Maximum path depth. |

## Takedown procedure

Receive the report at the abuse contact and follow the [signed request procedure](registry-deploy.md#operator-requests-and-takedowns).

1. **Malicious version.** Sign and send `malware-yank` for that version.
2. **Malicious package.** Send `delist` as well.
3. **Unrelated account took the name or reused the login.** Check the evidence.
4. **Ownership change after verification.** Send `transfer` with two signatures.
5. **Only for secrets or a legal demand.** Send `redact` to replace the package file.
6. **Redaction.** Record the reason in the abuse log.
7. Tell the author through the repository or abuse contact.

| Action | Client effect |
| --- | --- |
| `malware-yank` | The service re-signs at once. Clients that fetch fresh `meta.json` refuse the version in `--locked` installs. |
| `delist` | Removes the package from short-name resolution and search. The full `owner/name` still resolves with a warning. |
| `redact` | The service refreshes the snapshot so clients accept the rewrite. |

## Operator checklist

Use the [deployment reference](registry-deploy.md) and [key ceremonies](registry-keys.md) for setup and recovery.

- Unchecked steps require a person with the relevant accounts and authority.

**Implemented**

- [x] Distinct staging and production Workers, buckets, writer namespaces, and audiences in Wrangler.
- [x] Cron triggers in Wrangler.
- [x] Bootstrap script.
- [x] Dry-run and gated deployment script.
- [x] Verified keys upload script.
- [x] Kill-switch script.
- [x] Backup script.
- [x] Key rotation documentation.
- [x] Frozen writer recovery documentation.
- [x] Takedown documentation.
- [x] Credential incident documentation.

**Operator work**

- [ ] Open the hosting account.
- [ ] Enable Workers Paid.
- [ ] Enable R2.
- [ ] Set billing notifications.
- [ ] Decide custody of each offline root and backup.
- [ ] Generate the online keys.
- [ ] Distribute operator keys.
- [ ] Configure the public roots.
- [ ] Configure the operator keys.
- [ ] **Upload the online seed.**
- [ ] Upload the verified key list.
- [ ] Create the OAuth app for each environment.
- [ ] Create the GitHub token for each environment.
- [ ] **Configure their secrets.**
- [ ] Attach both custom domains.
- [ ] Set the client index URL.
- [ ] Verify the monitored abuse and security contacts.
- [ ] Verify the response targets.
- [ ] Add the dashboard rate-limiting rule.
- [ ] [Set up the public registry mirror](registry-mirror.md).
- [ ] Enable mirror expiry and frozen-writer alerts outside the hosting account.
- [ ] Verify the shared executable-parts rule in staging.
- [ ] Review the hold, account age, daily limit, and name policies in staging.
- [ ] Smoke-test staging.
- [ ] Record the tested staging commit.
- [ ] Deploy production.

## Open items

- The owner must configure production credentials, custom domains, dashboard limits, and mirror alerts.
- Follow the [owner checklist](registry-deploy.md#first-deployment).
- Prove both environments with live smoke checks only after the owner authorizes first deployment.
