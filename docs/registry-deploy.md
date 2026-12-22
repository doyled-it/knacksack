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

## First deployment

Complete staging first, then repeat for production. Run the scripts from the repository root. Set `env` to the environment name and `KS_REGISTRY_HOST` to its hostname above, without `https://`, a port, or a path. Use Wrangler, Git, curl, jq, shasum, `worker-build`, and the locked Rust toolchain on the deployment workstation.

1. Create or select the Cloudflare account, enable multifactor authentication, and subscribe to Workers Paid.
2. Set a billing notification at USD 10.
3. Set a second billing notification at USD 25.
4. Enable R2 for the account.
5. Confirm the selected registry hostname is in a zone managed by that account.
6. Set up Cloudflare Email Routing for `abuse@` and `security@` at the configured contact domain. Verify forwarding for both addresses.
7. Create a GitHub OAuth app for this environment, with device flow enabled. Record its client ID and generate its secret.
8. Create this environment's GitHub API token with read access to public GitHub repository data.
9. Build the operator tools with `cargo build -p registry-tools --locked`. Put the resulting binary on PATH or set `KS_REGISTRY_TOOLS` to its path.
10. Run `wrangler login` on the deployment workstation.
11. Run `scripts/registry/bootstrap.sh "$env" --yes` in a terminal. Type the environment name, then enter each secret at its own Wrangler prompt. If Wrangler offers to create the initial Worker, verify the account and name before accepting.
12. Run `scripts/registry/ceremony.sh init "$env"` with `KS_REGISTRY_KEYS_DIR` pointing at offline signing media. Follow the [key ceremony](registry-keys.md#initialize-an-environment) to back up the root and distribute the operator keys.
13. Run the `wrangler secret put ONLINE_KEY_SEED` command printed by the ceremony in the registry Worker configuration directory, using the seed on stdin. Transfer only the online seed to the deployment workstation.
14. In `crates/registry-worker/wrangler.jsonc`, set `CONTACT_DOMAIN`, `ONLINE_KEY_ID` and `OAUTH_CLIENT_ID`, and add the ceremony's public root and operator settings to `SERVICE_CONFIG_OVERLAY`. Commit and push the configuration before deployment.
15. Run `scripts/registry/publish-keys.sh "$env" "$KS_REGISTRY_KEYS_DIR/$env/keys.json" --yes`. Set `KS_REGISTRY_ROOT_KEYS` to the trusted public roots first, as whitespace-separated `id:base64` values with the `ed25519-public:` file marker removed. Keep the public list and all seed files in their designated locations when transferring to the deployment workstation.
16. Run `scripts/registry/deploy.sh "$env"` to review the bundle and preflight output.
17. Run `scripts/registry/deploy.sh "$env" --yes --first` before the domain is attached. Type the environment name. For production, use a clean, pushed `main` checkout and set `KS_STAGING_PROVEN` to the full commit SHA you exercised on staging.
18. In Workers & Pages, add the custom domain to the deployed Worker under **Settings > Domains & Routes**. Leave the preview and `workers.dev` URLs disabled.
19. Check `curl -fsS "https://$KS_REGISTRY_HOST/v1/health"` for `"frozen":false` and `"paused":false`.
20. Check `curl -fsS "https://$KS_REGISTRY_HOST/.well-known/security.txt"` for the monitored contacts.
21. Check `curl -fsS "https://$KS_REGISTRY_HOST/status"` for maintenance and index status. On a new empty store, wait for the first hourly maintenance run to create signed metadata.
22. From a client configured with this environment's trusted roots, run `ks search example` and confirm the signed index loads. Record the staging commit only after the staging smoke checks pass.

If production configuration changes the commit after the staging checks, deploy and smoke-test that commit on staging before proving it for production. For an update, omit `--first`. `--skip-staging-gate` is an explicit production override recorded in the script output. Reserve it for an operator decision.

## Cost controls and publishing pause

Cloudflare has no hard spend cap. Route both alerts to an attended address. Review request, CPU, Durable Object, and R2 usage when either alert fires.

In the zone dashboard, add a **Security > WAF > Rate limiting rules** rule for the registry hostnames. Match method `POST` and paths `/v1/publish`, `/v1/yank`, `/v1/unyank`, and paths starting with `/v1/operator/`. Count by client IP. Set a blocking response after a burst limit the plan supports, and test it on staging before applying it to production. Keep signed operator requests subject to the rule. The Worker uses service-level daily quotas as a second limit.

Run `scripts/registry/kill-switch.sh on "$env"` to pause publishes, hold release, and owner yank and unyank. The switch writes a Workers secret and applies without a code deploy. Operator takedowns and scheduled re-signing continue. Run `scripts/registry/kill-switch.sh off "$env"` to delete the secret, then use `scripts/registry/kill-switch.sh status "$env"` to check the effective state. Confirm Wrangler's delete prompt if it appears. For a hard stop, disable the custom domain or route in the dashboard. That also cuts off public reads and operator requests.

## Backup and rollback

Run `scripts/registry/backup.sh "$env" "$backup_dir"` with a private destination outside Git. The script compares the snapshot with `meta.json`, downloads every indexed file over HTTPS, and checks each SHA-256 and length. It tries the UTC date today and then yesterday for the private state export. Use `--date YYYY-MM-DD` to select an older export still retained in R2. Verify the backed-up signed index against the trusted roots before using it for recovery. Store the export under restricted access because it contains holds and workflow pins.

From the registry Worker configuration directory, run `wrangler rollback --env "$env"` to roll back the Worker deployment. This does not roll back R2 data or Durable Object storage. Check the effective kill switch, verify signed metadata and compare the served serial with the external mirror after rollback.

## Frozen writer

Pause publishing. Compare the last known good signed metadata and snapshot in the external mirror with the current R2 objects. Use a verified backup to repair missing or partially written package files, hints, snapshot and metadata. Keep the objects consistent and preserve the index serial floor clients have seen. If private state also needs recovery, use the Durable Object recovery controls and the dated export to reconcile workflow pins and holds before resuming publishes.

Send the `unfreeze` action with body `{}` and one operator signature using the commands below. The action rechecks consistency and leaves the writer frozen if the store still disagrees with the index. Confirm that `/v1/health` reports `"frozen":false`, that a pinned client can read the index, and that scheduled maintenance succeeds before turning the kill switch off.

## Expiry and mirror alerts

Run the mirror outside the Cloudflare account. Every 30 minutes it should fetch the keys, metadata, snapshot, and health status, verify the signatures against pinned roots, and append accepted metadata to protected history. Alert when metadata expires in less than 12 hours, the key list expires in less than 21 days, a serial decreases, or the writer is frozen. Investigate failed verification or fetches as well. Hourly maintenance retries stale metadata, and the daily run normally refreshes it. Use the [key list refresh procedure](registry-keys.md#refresh-the-key-list) before the key list expires.

## Operator requests and takedowns

Use fresh UTC timestamps and nonces for each request. Set `action` to the action name, and save its exact JSON body as `body.json` in a private directory. Set `operator_a` and `operator_b` to the configured key IDs. Each custodian signs the same deployment ID, body, timestamp, and nonce on their own machine. Bring back the signature files and use them before the ten-minute window closes.

```sh
issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)
nonce=$(openssl rand -hex 16)
registry-tools operator-sign --deployment-id "$env" --key-id "$operator_a" \
  --seed "$seed_a" --action "$action" --body body.json \
  --issued-at "$issued" --nonce "$nonce" --out sig-a.json
```

For `transfer` and `redact`, get a second signature from the independent custodian using the same command with their key ID and seed and `--out sig-b.json`. Assemble and send the one-signature request as follows. For two signatures, add `--sig sig-b.json --operator-key "$operator_b:$pub_b"` to assembly.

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

- **Online signing key.** Pause publishing or disable the route if the compromised signer is still serving traffic. Compare the last verified serial and index with the mirror. Use the [online key revocation ceremony](registry-keys.md#revoke-an-online-key) to publish a higher-serial list without the exposed key. Replace `ONLINE_KEY_SEED` and deploy the matching `ONLINE_KEY_ID`. Check metadata after scheduled re-signing and verify the fresh signature against the pinned roots before resuming service. Coordinate the switch so clients spend as little time as possible with metadata signed by the revoked key. Record the affected window and notify clients.
- **GitHub API token or OAuth app secret.** Pause publishing and revoke the exposed value at GitHub. Generate a replacement for the affected environment and enter it at `wrangler secret put GITHUB_API_TOKEN --env "$env"` or `wrangler secret put OAUTH_CLIENT_SECRET --env "$env"`, from the registry Worker configuration directory. Redeploy the verified configuration, test the affected GitHub flow, and resume publishing after reviewing the publish and hold records.

## Script refusal conditions

- `deploy.sh` rejects a dirty tree, production off `main`, or a HEAD absent from remote-tracking branches. It performs a dry run before it asks for confirmation. Actual deployment requires `--yes` and an exact typed environment name. Production also needs a matching staging proof or the explicit override. A frozen writer, an unresolved cron failure less than two hours old, or invalid health data blocks deployment. The script prints the first attention reason from the status page. `--first` permits unavailable health only before the first deployment and is refused when an HTTP endpoint responds.
- `bootstrap.sh` prints the plan without `--yes`. It refuses a mismatched confirmation and stops if bucket creation fails for any reason other than an existing bucket. Enter the credentials at Wrangler's prompts.
- `publish-keys.sh` checks the candidate with `registry-tools verify-keys` before any upload. Missing pins, expired or invalid keys, and a serial at or below the served list block the write. A valid candidate with less than 21 days left still verifies, with a warning. Without a reachable live list, compare the candidate serial with your deployment records. Serialize key uploads for each environment. The upload requires `--yes` and the typed environment.
- `kill-switch.sh` requires the typed environment for `on` and `off`. The `status` command requires a health response carrying a boolean switch state.
- `backup.sh` refuses a destination inside Git, an existing timestamped folder, an invalid snapshot, mismatched bytes, or an unavailable state export. It removes partial backups on failure.
