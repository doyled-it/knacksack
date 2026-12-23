<!-- diataxis: reference -->

# Registry deployment

A Cloudflare Worker serves the public index from R2 and forwards registry writes and health requests to one SQLite-backed Durable Object per environment. That object checks publish requests, records workflow pins and holds, and writes signed index updates with metadata committed last. The hourly job releases due holds and retries stale or missing metadata. The daily job re-signs the index and exports pins and holds to the private R2 prefix `_state/`. See the [service reference](registry-service.md) and [index format](registry-index.md).

## Environments

- **Staging.** Worker and R2 bucket `knacksack-registry-staging`. Deployment ID `staging`. OIDC audience `knacksack-registry-staging`. Attach `registry-staging.knacksack.doyled-it.com`.
- **Production.** Worker `knacksack-registry` and R2 bucket `knacksack-registry-production`. Deployment ID `production`. OIDC audience `knacksack-registry`. Attach `registry.knacksack.doyled-it.com`.

Each Worker has its own `WRITER` namespace, GitHub OAuth app and client ID, GitHub API token, offline root, online signing key, and operator keys. Keep the staging root pins out of the production client configuration. Both environments use a binding named `INDEX` for their respective R2 buckets.

| Kind | Name |
| --- | --- |
| Worker secret | `GITHUB_API_TOKEN` |
| Worker secret | `OAUTH_CLIENT_SECRET` |
| Worker secret | `ONLINE_KEY_SEED` |
| Optional Worker secret | `KILL_SWITCH` |
| Worker variable | `ENVIRONMENT` |
| Worker variable | `ONLINE_KEY_ID` |
| Worker variable | `OAUTH_CLIENT_ID` |
| Worker variable | `CONTACT_DOMAIN` |
| Worker variable | `SERVICE_CONFIG_OVERLAY` |
| Worker variable | `GITHUB_API_BASE` |
| Worker variable | `GITHUB_JWKS_URL` |
| Worker variable | `GITHUB_ARCHIVE_ORIGIN` |
| Operator shell | `KS_REGISTRY_HOST` |
| Operator shell | `KS_REGISTRY_ROOT_KEYS` |
| Operator shell | `KS_REGISTRY_KEYS_DIR` |
| Operator shell | `KS_STAGING_PROVEN` |
| Tool override | `KS_WRANGLER` |
| Tool override | `KS_CURL` |
| Tool override | `KS_REGISTRY_TOOLS` |
| Tool override | `KS_JQ` |
| Tool override | `KS_GIT` |

## Select the public host

Set `env` to `staging` or `production`. Export the corresponding hostname before running the examples that use `KS_REGISTRY_HOST`.

```sh
case "$env" in
    staging) export KS_REGISTRY_HOST=registry-staging.knacksack.doyled-it.com ;;
    production) export KS_REGISTRY_HOST=registry.knacksack.doyled-it.com ;;
esac
```

## First deployment

Complete staging first, then repeat for production. Run the scripts from the repository root. Set `env` to the environment name. The scripts select the public host from `scripts/registry/environments.env`. Follow [Select the public host](#select-the-public-host) before running the curl checks. Use Wrangler, Git, curl, jq, shasum, `worker-build`, and the locked Rust toolchain on the deployment workstation.

1. Create or select the Cloudflare account, enable multifactor authentication, and subscribe to Workers Paid. Record the account ID from Workers & Pages. Set `CLOUDFLARE_ACCOUNT_ID` on the deployment workstation if Wrangler has access to several accounts.
2. Set billing notifications at USD 10 and USD 25. Enable R2 for the account.
3. Confirm the registry hostname is in a zone managed by that account. Choose the real contact domain for `CONTACT_DOMAIN`. Set up Email Routing and verify forwarding for `abuse@` and `security@` at that domain.
4. Create a GitHub OAuth app for this environment with device flow enabled. Record its client ID and generate its secret. Create its GitHub API token with read access to public GitHub repository data.
5. Create the mirror repository outside the Cloudflare account. The scheduled workflow arrives with the mirror task. Enable verification and alerts after that task lands and before launch. Create the public staging sample repository for publish and read checks.
6. Record the abuse and security response targets, the key-list lifetime, the hold period, the minimum account age, and the daily limits. Name the second backup holder and confirm separate offline custody.
7. Build the operator tools with `cargo build -p registry-tools --locked`. Put the binary on PATH or set `KS_REGISTRY_TOOLS`. Run `wrangler login` on the deployment workstation.
8. Run `scripts/registry/bootstrap.sh "$env" --yes` from a terminal. Type the environment name, then enter each secret at its own Wrangler prompt. If Wrangler offers to create the initial Worker, verify the account and name before accepting.
9. Run `scripts/registry/ceremony.sh init "$env"` with `KS_REGISTRY_KEYS_DIR` pointing at offline signing media. Follow the [key ceremony](registry-keys.md#initialize-an-environment) to back up the root and distribute the operator keys.
10. Run the `wrangler secret put ONLINE_KEY_SEED` command printed by the ceremony in the Worker configuration directory with the seed on stdin. Keep the root and operator seeds in offline custody.
11. In `crates/registry-worker/wrangler.jsonc`, set `CONTACT_DOMAIN`, `ONLINE_KEY_ID`, and `OAUTH_CLIENT_ID`. From the `ServiceConfig` section of `registry-tools config-fragment` output, copy `transfer_threshold` into the top of `SERVICE_CONFIG_OVERLAY` before any table, then copy the complete `[root_keys]` and `[operator_keys]` tables. Keep the existing `deployment_id` and OIDC audience lines. Commit and push the configuration before deployment.
12. Set `KS_REGISTRY_ROOT_KEYS` to the configured roots as whitespace-separated `id:base64` values, removing the `ed25519-public:` file marker. Run `scripts/registry/publish-keys.sh "$env" "$KS_REGISTRY_KEYS_DIR/$env/keys.json" --yes`. For the first list, add `--live-list-unreachable` if the public host has no reachable endpoint yet. Confirm the serial against the deployment records before accepting the warning.
13. Run `scripts/registry/deploy.sh "$env"` to review the bundle and preflight output.
14. Run `scripts/registry/deploy.sh "$env" --yes --first` before the domain is attached. Type the environment name after reviewing the checks. For production, use a clean `main` checkout at the current remote `main` tip and set `KS_STAGING_PROVEN` to the full commit SHA you exercised on staging.
15. In Workers & Pages, add the custom domain under **Settings > Domains & Routes**. Leave the preview and `workers.dev` URLs disabled.
16. Add the rate-limiting rule described below and test it against staging before applying it to production.
17. [Select the public host](#select-the-public-host), then run `curl -sS -w '\nHTTP %{http_code}\n' "https://$KS_REGISTRY_HOST/v1/health"` and check the deployment ID, `"frozen":false`, and `"paused":false`. An HTTP 503 can report `daily job has not run` from two hours after the first signed metadata until the daily run at 04:00 UTC. Read the JSON reason before deciding whether it needs intervention.
18. Check the monitored contacts at `/.well-known/security.txt` and the maintenance and index state at `/status`. On a new empty store, the first hourly maintenance run can create signed metadata.
19. Drill the kill switch on staging. Turn it on, wait up to 30 seconds for cached health, confirm the pause and the sample repository's blocked publish, then turn it off and verify publishing resumes.
20. From a client configured with this environment's trusted roots, run `ks search example` and confirm the signed index loads. Record the staging commit only after the staging smoke checks pass. Confirm that the mirror can read the index and sends alerts before opening the registry to publishers.

If production configuration changes the commit after the staging checks, deploy and smoke-test that commit on staging before proving it for production. For an update, omit `--first`. Reserve `--skip-staging-gate` for an explicit production decision.

Use `deploy.sh "$env" --yes --recover` to ship a fix when health is unavailable or would block the deployment. Keep the checkout and staging proof ready, review the recovery warning, then type `recover staging` or `recover production`. Recovery skips the health gate only. Frozen storage still needs the recovery steps below.

## Cost controls and publishing pause

Cloudflare has no hard spend cap. Route both alerts to an attended address. Review request, CPU, Durable Object, and R2 usage when either alert fires.

In the zone dashboard, add a **Security > WAF > Rate limiting rules** rule for the registry hostnames. Match method `POST` and paths `/v1/publish`, `/v1/yank`, `/v1/unyank`, and paths starting with `/v1/operator/`. Also rate limit `GET /v1/health`. Count by client IP. Set a blocking response after a burst limit the plan supports, and test it on staging before applying it to production. Keep signed operator requests subject to the rule. The Worker uses service-level daily quotas as a second limit.

Run `scripts/registry/kill-switch.sh on "$env"` to pause publishes, hold release, and owner yank and unyank. The switch writes a Workers secret and applies without a code deploy. Operator takedowns and scheduled re-signing continue. Run `scripts/registry/kill-switch.sh off "$env"` to delete the secret, then use `scripts/registry/kill-switch.sh status "$env"` to check the effective state. Health can lag by up to 30 seconds because it is cached at the edge. The deploy and status scripts print the `Age` header in seconds when present. Confirm Wrangler's delete prompt if it appears. For a hard stop, disable the custom domain or route in the dashboard. That also cuts off public reads and operator requests.

## Backup and rollback

Run `scripts/registry/backup.sh "$env" "$backup_dir"` with a private destination outside Git. The script compares the snapshot with `meta.json`, downloads every indexed file over HTTPS, and checks each SHA-256 and length. It tries the UTC date today and then yesterday for the private state export. Use `--date YYYY-MM-DD` to select an older export still retained in R2. The public backup checks the snapshot digest and file contents, with a limit of 10,000 listed files, 16 MiB per public file and 512 MiB across the listed files. It uses a `.partial` directory until all checks complete. Store the export under restricted access because it contains holds and workflow pins.

From the Worker configuration directory, run `wrangler rollback --env "$env"` to roll back the Worker deployment. R2 data and Durable Object storage stay in place. Whether Cloudflare restores earlier secret values is unverified. After any rollback, repeat the ceremony's `ONLINE_KEY_SEED` secret step with a valid, non-revoked seed that matches the selected version’s key ID. Check `kill-switch.sh status "$env"`, reapply the intended switch setting, and review the GitHub secrets. Use a pinned client and the external mirror to check the served serial and index.

## Frozen writer

Pause publishing. Compare the last known good signed metadata and snapshot in the external mirror with the current R2 objects. Use the backups for manual reconstruction of the R2 objects in the Cloudflare dashboard. Keep package files, hints, snapshot, and metadata consistent and preserve the index serial floor clients have seen.

There is no Durable Object import or restore command. Use the dated export to identify previous pins and holds. Operators can send `reject-hold` to discard an existing hold, `clear-pin` to remove an existing workflow pin, and `unfreeze` to ask the writer to recheck the repaired index.

Send the `unfreeze` action with body `{}` and one operator signature using the commands below. The action rechecks consistency and leaves the writer frozen if the store still disagrees with the index. Confirm that `/v1/health` reports `"frozen":false`, that a pinned client can read the index, and that scheduled maintenance succeeds before turning the kill switch off.

## Expiry and mirror alerts

Launch waits for the external mirror workflow from the mirror task and for its alerts to be enabled. Every 30 minutes the mirror should fetch the keys, metadata, snapshot, and health status, verify the signatures against pinned roots, and append accepted metadata to protected history. Alert when metadata expires in less than 12 hours, the key list expires in less than 21 days, a serial decreases, or the writer is frozen. Investigate failed verification or fetches as well. Hourly maintenance retries stale metadata, and the daily run normally refreshes it. Use the [key list refresh procedure](registry-keys.md#refresh-the-key-list) before the key list expires.

## Operator requests and takedowns

Use fresh UTC timestamps and nonces for each request. Set `action` to the action name, and save its exact JSON body as `body.json` in a private directory. Set `operator_a` and `operator_b` to the configured key IDs. Set `seed_a` to the primary custodian’s private seed file on their signing machine and `pub_a` and `pub_b` to the corresponding tagged public-key files on the assembly machine. The second custodian uses their own private seed. Each `--out` path must be new. Each custodian signs the same deployment ID, body, timestamp, and nonce on their own machine. Bring back the signature files and use them before the ten-minute window closes.

```sh
issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)
nonce=$(openssl rand -hex 16)
registry-tools operator-sign --deployment-id "$env" --key-id "$operator_a" \
  --seed "$seed_a" --action "$action" --body body.json \
  --issued-at "$issued" --nonce "$nonce" --out sig-a.json
```

For `transfer` and `redact`, get a second signature from the independent custodian using the same signing command with their key ID and seed and `--out sig-b.json`. Share the original `issued`, `nonce`, and exact body with that custodian. Reuse those values for signing and assembly. [Select the public host](#select-the-public-host), then assemble and send the one-signature request as follows. For two signatures, add `--sig sig-b.json --operator-key "$operator_b:$pub_b"` to assembly.

```sh
registry-tools operator-assemble --deployment-id "$env" --operator-key "$operator_a:$pub_a" \
  --action "$action" --body body.json --issued-at "$issued" --nonce "$nonce" \
  --sig sig-a.json --out request.json
curl -fsS -H 'Content-Type: application/json' --data-binary @request.json \
  "https://$KS_REGISTRY_HOST/v1/operator/$action"
```

1. Record the report and the package version. Use `malware-yank` with body fields `key` (full `owner/name`), `version`, and `reason` for a confirmed malicious version.
2. Use `delist` with `key` and `reason` if the entire package should leave search and short-name resolution.
3. Use `transfer` with `key`, the new numeric `owner_id` and `repo_id`, and `reason` after verifying ownership evidence. Collect two signatures.
4. Use `redact` only for exposed secrets or a legal demand. Set `path` to the indexed package file and `replacement` to the complete replacement JSONL text. Collect two signatures and follow the [redaction constraints](registry-service.md#operator-actions).
5. Verify the updated signed index and tell the reporter and package author what changed.

## Leaked credentials

- **Online signing key.** Pause publishing or disable the route if the compromised signer is still serving traffic. Compare the last verified serial with the mirror. Use the [revocation ceremony](registry-keys.md#revoke-an-online-key) to publish a higher-serial list without the exposed key. Set the new `ONLINE_KEY_SEED` and deploy the matching `ONLINE_KEY_ID`. The secret takes effect before the ID update, and signing fails until they match. The ID change needs a commit. Production also needs a matching `KS_STAGING_PROVEN` or an explicit `--skip-staging-gate`. A daily failure during the mismatch blocks regular deployment for two hours. Use `--recover` and its recovery phrase if that failure would block the fix. There is no manual re-sign action. For existing metadata the hourly job re-signs only after 24 hours of age, so clients may reject the old signature until the 04:00 UTC daily run. Check the new signature using a pinned client before resuming service, record the affected window, and notify clients.
- **GitHub API token or OAuth app secret.** Pause publishing and revoke the exposed value at GitHub. Generate a replacement for the affected environment and enter it at `wrangler secret put GITHUB_API_TOKEN --env "$env"` or `wrangler secret put OAUTH_CLIENT_SECRET --env "$env"`, from the registry Worker configuration directory. Redeploy the verified configuration, test the affected GitHub flow, and resume publishing after reviewing the publish and hold records.

## Script refusal conditions

- `deploy.sh` rejects a dirty tree. Production requires a local `main` checkout whose HEAD equals the current `origin` main tip, plus staging proof or its explicit override. Staging requires HEAD on a remote-tracking branch. Deployment requires `--yes` and the exact typed phrase after the checks. The script aborts if the checkout changes while it waits for confirmation. Piped input can supply that phrase. A frozen writer, a recent unresolved cron failure, or invalid health blocks normal deployment. `--first` allows an unreachable host for the first deployment and is refused when a host responds. `--recover` skips only health and uses a recovery phrase.
- `bootstrap.sh` prints its plan without `--yes`. Actual bootstrap requires a terminal, the typed environment, an unchanged Worker configuration, and successful Wrangler prompts for the secrets.
- `publish-keys.sh` verifies the candidate against the selected Worker overlay. Missing or mismatched root pins, expired or invalid keys, and a serial at or below the live list block the upload. A valid candidate with less than 21 days left produces a warning. If the live list is unreachable, compare serials with deployment records and supply `--live-list-unreachable`. Review all checks before typing the environment. The script rechecks the keys file, Worker configuration, and live serial after confirmation. Serialize key uploads for each environment.
- `kill-switch.sh` requires the typed environment for `on` and `off`. These actions use the typed name without a `--yes` flag or health preflight so the switch remains usable in emergencies. The `status` command checks the deployment ID and pause state from health.
- `backup.sh` rejects a destination inside Git, an existing backup folder, an invalid or oversized snapshot, mismatched bytes, or an unavailable state export. On an interrupted run, remove an abandoned `.partial` directory only after confirming no backup is still using it.
- The scripts reject `KS_REGISTRY_HOST` when it differs from the selected environment’s tracked public host.

## Staging proof

Run the proof after [first deployment](#first-deployment) and owner approval.
Follow the [owner checklist](registry-staging-checklist.md) to prepare the
sample and push its tags one at a time. Merge PR 144 and deploy a commit
containing its search fix before starting. The runner checks the operator's
recorded deployment revision for that commit before a full run or takedown.
The health response verifies the environment ID and writer state. Record the
deployed Git SHA from the deployment itself, since health omits the Git SHA.
Start after the first signed metadata is available and staging health returns
HTTP 200. If health reports that the daily job has yet to run, wait for 04:00 UTC.
Use a disposable public sample because the takedown changes its staging
registry record permanently. Start with the unlisted
[sample repository template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample).
Push the sample commits to the default branch before pushing the matching
tags. The `v0.1.0` tag starts the OIDC workflow. The runner prompts for
`v0.1.1` before `device`, `v0.1.2` before the takedown publish, and
`release/0.2.0` before `slash-tag`. Push each tag when prompted.

From the knacksack checkout at the deployed revision, build both binaries and
set the staging public pins and OAuth client ID. Set `operator_media` to a
private directory outside Git with the `staging-operator-primary.seed`,
`staging-operator-custodian.seed`, and corresponding tagged `.pub` files.
Run this staging-only drill with both custodians present and their approval.
Keep their keys on separate private media except during this agreed exercise.
Use a dedicated operator-only directory. Never point `KS_OPERATOR_KEY_DIR`
at the ceremony's staging directory, which also contains root and online
seeds. Use Python 3.11 or later, curl 7.76 or later, Git and an authenticated
Wrangler session.

```sh
cargo build --locked --bin ks
cargo build --locked -p registry-tools
export KS_KS="$PWD/target/debug/ks"
export KS_STAGING_REF="$deployed_staging_sha"
export KS_REGISTRY_TOOLS="$PWD/target/debug/registry-tools"
export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"
export KS_STAGING_OAUTH_CLIENT_ID="$staging_oauth_client_id"
export KS_OPERATOR_KEY_DIR="$operator_media"
sample=doyled-it/knacksack-registry-sample
work=docs/superpowers/registry-live
mkdir -p "$work"
scripts/registry/staging-proof.sh --dry-run staging "$sample" "$work/plan.md"
scripts/registry/staging-proof.sh staging "$sample" "$work/registry-live.md"
```

Pass a local sample checkout in place of `"$sample"` to read its GitHub
origin. The proof uses scratch clones and projects, isolates each `ks`
invocation from the real home, and uses no agent CLI. `gh` is optional.
When available, it watches the initial tag's workflow and checks its exit
status. If absent, the runner still checks the version through the signed
index. If GitHub has yet to list the run, let it appear and retry the OIDC
step. Open the device verification URL and enter the code printed on the
terminal for each device-flow prompt. The transcript records a redacted
prompt and each command's output and exit status.

Type `takedown staging` to authorize the permanent malware yank and delist.
Type `staging` when the kill-switch script requests confirmation for each
change. If Wrangler prompts for confirmation, complete that prompt on the terminal.

The ordinary yank blocks new resolutions of the exact version. An existing
lock can still sync with a warning. The malware yank must block both paths.
The kill-switch drill verifies that `POST /v1/publish` returns HTTP 503
with `publish_disabled` and then restores publishing. If the runner is
terminated during the drill, use `scripts/registry/kill-switch.sh status staging`
and, if paused, run `scripts/registry/kill-switch.sh off staging`. On the
current client, `release/0.2.0` is refused by the local tag-to-version check.
That result leaves the GitHub slash-tag lookup unexercised.

Each invocation requires a fresh output path. Use `--only` with `health`,
`oidc`, `install`, `device`, `yank`, `takedown`, `takedown-check`,
`kill-switch`, or `slash-tag`. Every live invocation checks staging health
before its selected step. If the ordinary yank stops before unyank,
`--only yank` checks the signed index and resumes at unyank. Run the full
yank step again if you still need the refusal or locked-install evidence.
The takedown step reads the signed index before writing and resumes from
the state found there. It requires the saved lock before delisting. The read-only
`takedown-check` step repeats the client checks without publishing or signing
anything. Use a transcript path in the same directory on retries to reuse the
pre-takedown lock in `.staging-proof-locks/`. Preserve the first failure.

```sh
scripts/registry/staging-proof.sh --only oidc staging "$sample" "$work/oidc-retry.md"
scripts/registry/staging-proof.sh --only takedown-check staging "$sample" "$work/takedown-check.md"
scripts/registry/staging-proof.sh --only kill-switch staging "$sample" "$work/kill-switch.md"
```

### Gate G evidence

Review the output for private data, then use the verified transcript for
`docs/proof/registry-live.md`. Attach that transcript, any retry transcripts,
the deployed commit SHA, and the sample Actions run link to the pull request.
Mark the gate incomplete if any expected result is missing. Record GitHub's
slash-tag lookup as unexercised when the client refuses the tag locally.
Attach the frozen-writer drill's health, repair and recovery results. Keep
seed files, device codes and signed operator request files out of the evidence.

### Frozen-writer drill

Use the staging bucket and an agreed maintenance window that covers the daily
04:00 UTC run. Wait until the sample has been published and all automated
proof steps have finished.

1. Run `scripts/registry/kill-switch.sh on staging` and verify that the
   health response reports the staging deployment and `paused: true`.
2. Download the exact original bytes of
   `v1/p/doyled-it/knacksack-registry-sample.jsonl` from staging R2 to private
   scratch. Record its SHA-256 and verify it against the signed snapshot.
   Keep that backup until recovery is verified.
3. In the staging R2 dashboard, replace only that object with a file containing
   the seven ASCII bytes `damaged`. Leave keys, metadata and snapshot intact.
4. Wait for the scheduled consistency check. Save the health response that
   reports `frozen: true` and HTTP 503. If the check does not run in the window,
   restore the original bytes before ending the window.
5. Upload the exact original bytes to the same object and compare its
   SHA-256 with the saved digest.
6. Send the signed `unfreeze` action with body `{}` under the
   [operator procedure](#operator-requests-and-takedowns). Verify that health
   reports `frozen: false` and the pinned client reads the index.
7. Keep publishing paused until the next successful daily maintenance run
   clears the drill failure. A re-sign alone leaves `index_inconsistent`
   recorded, so health continues to return HTTP 503. Allow up to 24 hours
   for the next daily run. Expect mirror failure emails during this window.
   Confirm that health reports `last_cron_failure: null` after the daily run.
8. Run `scripts/registry/kill-switch.sh off staging` and verify that health
   returns HTTP 200 after the edge cache refreshes.

The native service test `operator_unfreeze_requires_a_consistent_repaired_store`
exercises this package-object change and recovery against a memory store.

### Gate S screenshots

Capture each page at 1280 px and 390 px, once in light mode and once in dark
mode. Attach all 12 screenshots to the pull request. Use
`docs/proof/registry-live-shots/` for local captures and keep the directory
out of Git.

- `/`
- `/status`
- `/.well-known/security.txt`
