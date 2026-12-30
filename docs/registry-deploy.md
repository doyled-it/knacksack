<!-- diataxis: reference -->

# Registry deployment

A Cloudflare Worker serves the public index from R2 and routes writes and health requests to a Durable Object.

- Each environment has one SQLite-backed Durable Object.
- The Durable Object verifies publishes.
- It records workflow pins and holds.
- It commits signed metadata last.

**Scheduled jobs**

- **Hourly:** release due holds and retry stale or missing metadata.
- **Daily:** re-sign the index and export pins and holds to the private R2 prefix `_state/`.

See the [service reference](registry-service.md) and [index format](registry-index.md).

## Environments

Use the settings for the environment you are deploying.

| Setting | Staging | Production |
| --- | --- | --- |
| Worker | `knacksack-registry-staging` | `knacksack-registry` |
| R2 bucket | `knacksack-registry-staging` | `knacksack-registry-production` |
| Deployment ID | `staging` | `production` |
| OIDC audience | `knacksack-registry-staging` | `knacksack-registry` |
| Custom domain | <code>registry-staging.<wbr>knacksack.<wbr>doyled-it.com</code> | <code>registry.<wbr>knacksack.<wbr>doyled-it.com</code> |

**Each environment has its own**

- `WRITER` namespace.
- GitHub OAuth app and client ID.
- GitHub API token.
- Offline root.
- Online signing key.
- Operator keys.

> [!WARNING]
> Keep staging root pins out of the production client configuration.

- Both environments bind their own R2 bucket as `INDEX`.

| Kind | Name | Default |
| --- | --- | --- |
| Worker secret | `GITHUB_API_TOKEN` | None |
| Worker secret | `OAUTH_CLIENT_SECRET` | None |
| Worker secret | `ONLINE_KEY_SEED` | None |
| Optional Worker secret | `KILL_SWITCH` | Unset (publishing enabled) |
| Worker variable | `ENVIRONMENT` | [Selected environment](#environments) |
| Worker variable | `ONLINE_KEY_ID` | `UNSET` in the tracked config |
| Worker variable | `OAUTH_CLIENT_ID` | `UNSET` in the tracked config |
| Worker variable | `CONTACT_DOMAIN` | `example.org` in the tracked config |
| Worker variable | `SERVICE_CONFIG_OVERLAY` | Deployment ID and audience from the tracked environment |
| Worker variable | `GITHUB_API_BASE` | `https://api.github.com` |
| Worker variable | `GITHUB_JWKS_URL` | `https://token.actions.githubusercontent.com/.well-known/jwks` |
| Worker variable | `GITHUB_ARCHIVE_ORIGIN` | `https://codeload.github.com` |
| Operator shell | `KS_REGISTRY_HOST` | Selected environment's tracked host |
| Operator shell | `KS_REGISTRY_ROOT_KEYS` | None |
| Operator shell | `KS_REGISTRY_KEYS_DIR` | None |
| Operator shell | `KS_STAGING_PROVEN` | None |
| Tool override | `KS_WRANGLER` | `wrangler` |
| Tool override | `KS_CURL` | `curl` |
| Tool override | `KS_REGISTRY_TOOLS` | `registry-tools` |
| Tool override | `KS_JQ` | `jq` |
| Tool override | `KS_GIT` | `git` |

## Select the public host

- Set `env` to `staging` or `production`.

Export the matching hostname before running examples that use `KS_REGISTRY_HOST`:

```console
$ case "$env" in
    staging) export KS_REGISTRY_HOST=registry-staging.knacksack.doyled-it.com ;;
    production) export KS_REGISTRY_HOST=registry.knacksack.doyled-it.com ;;
esac
```

## First deployment

Complete staging first, then repeat for production.

- Run the scripts from the repository root.
- Set `env` to the environment name.
- The scripts select the public host from `scripts/registry/environments.env`.
- Follow [Select the public host](#select-the-public-host) before running the curl checks.

**Tools on the deployment workstation**

- Wrangler
- Git
- curl
- jq
- shasum
- `worker-build`
- The locked Rust toolchain

### Prepare accounts

1. Create or select the Cloudflare account.

2. Enable multifactor authentication.

3. Subscribe to Workers Paid.

4. Record the account ID from Workers & Pages.

5. **Wrangler has access to several accounts.** Set `CLOUDFLARE_ACCOUNT_ID` on the deployment workstation.

6. Set billing notifications at USD 10 and USD 25.

7. Enable R2 for the account.

8. Confirm the registry hostname is in a zone managed by that account.

9. Choose the real contact domain for `CONTACT_DOMAIN`.

10. Set up Email Routing.

11. Verify forwarding for `abuse@` and `security@` at that domain.

12. Create a GitHub OAuth app for this environment with device flow enabled.

13. Record the app's client ID.

14. **Generate the app's secret.**

15. **Create the GitHub API token with read access to public GitHub repository data.**

16. Create the mirror repository outside the Cloudflare account.

17. Enable mirror verification after the scheduled workflow lands and before launch.

18. Enable mirror alerts after the scheduled workflow lands and before launch.

19. Create the public staging sample repository for publish and read checks.

### Record limits and custody

1. Record the abuse and security response targets.

2. Record the key-list lifetime.

3. Record the hold period.

4. Record the minimum account age.

5. Record the daily limits.

6. Name the second backup holder.

7. **Confirm separate offline custody.**

### Bootstrap and keys

1. Build the operator tools:

   ```console
   $ cargo build -p registry-tools --locked
   ```

2. Put the binary on PATH or set `KS_REGISTRY_TOOLS`.

3. Sign in on the deployment workstation:

   ```console
   $ wrangler login
   ```

4. **Start bootstrap from a terminal**:

   ```console
   $ scripts/registry/bootstrap.sh "$env" --yes
   ```

5. Type the environment name.

6. **Enter each secret at its own Wrangler prompt.**

7. **Wrangler offers to create the initial Worker.** Verify the account and name before accepting.

8. **Point `KS_REGISTRY_KEYS_DIR` at offline signing media.**

9. Initialize the environment's keys:

   ```console
   $ scripts/registry/ceremony.sh init "$env"
   ```

10. **Back up the root.** See the [key ceremony](registry-keys.md#initialize-an-environment).

11. **Distribute the operator keys.** See the [key ceremony](registry-keys.md#initialize-an-environment).

12. **In the Worker configuration directory, run the printed `wrangler secret put ONLINE_KEY_SEED` command.** Supply the seed on stdin.

13. **Keep root and operator seeds in offline custody.**

### Configure and publish keys

1. Set `CONTACT_DOMAIN` in `crates/registry-worker/wrangler.jsonc`.

2. Set `ONLINE_KEY_ID` in that file.

3. Set `OAUTH_CLIENT_ID` in that file.

4. Copy `transfer_threshold` from the `ServiceConfig` output of `registry-tools config-fragment` into `SERVICE_CONFIG_OVERLAY` before any table.

5. Copy the complete `[root_keys]` and `[operator_keys]` tables from that output.

6. Keep the existing `deployment_id` and OIDC audience lines.

7. Commit the configuration.

8. Push the configuration before deployment.

9. Set `KS_REGISTRY_ROOT_KEYS` to the configured roots as whitespace-separated `id:base64` values without the `ed25519-public:` file marker.

**First list with an unreachable public endpoint.** Add `--live-list-unreachable` to the command below. Before accepting the warning, confirm the serial against the deployment records.

10. Publish the key list:

    ```console
    $ scripts/registry/publish-keys.sh "$env" "$KS_REGISTRY_KEYS_DIR/$env/keys.json" --yes
    ```

### Deploy

1. Review the bundle and preflight output:

   ```console
   $ scripts/registry/deploy.sh "$env"
   ```

2. **Production.** Use a clean `main` checkout at the current remote `main` tip.

3. **Production.** Set `KS_STAGING_PROVEN` to the full commit SHA you exercised on staging.

4. Deploy before attaching the domain:

   ```console
   $ scripts/registry/deploy.sh "$env" --yes --first
   ```

5. Review the checks.

6. Type the environment name.

7. In Workers & Pages, add the custom domain under **Settings > Domains & Routes**.

8. Leave the preview and `workers.dev` URLs disabled.

9. Add the [rate-limiting rule](#cost-controls-and-publishing-pause).

10. Test the rule against staging before applying it to production.

### Verify

1. [Select the public host](#select-the-public-host).

2. Fetch health:

   ```console
   $ curl -sS -w '\nHTTP %{http_code}\n' "https://$KS_REGISTRY_HOST/v1/health"
   ```

3. Check the deployment ID.

4. Check for `"frozen":false`.

5. Check for `"paused":false`.

6. **HTTP 503.** Read the JSON reason before deciding whether to intervene.

   **HTTP 503 can report `daily job has not run`** from two hours after the first signed metadata until the daily run at 04:00 UTC.

7. Check the monitored contacts at `/.well-known/security.txt`.

8. Check maintenance and index state at `/status`.

9. **Staging kill-switch drill.** Turn publishing off.

10. Wait up to 30 seconds for cached health.

11. Confirm the pause.

12. Confirm the sample repository's publish is blocked.

13. Turn the kill switch off.

14. Verify publishing resumes.

15. Search from a client configured with this environment's trusted roots:

    ```console
    $ ks search example
    ```

16. Confirm the signed index loads.

17. Record the staging commit only after the staging smoke checks pass.

18. Confirm the mirror can read the index before opening the registry to publishers.

19. Confirm the mirror sends alerts before opening the registry to publishers.

### Startup timing

- **Empty store.** The first hourly maintenance run can create signed metadata.

### Updates and recovery

- **Production configuration changes the commit.** Deploy and smoke-test that commit on staging before proving it for production.
- **Update.** Omit `--first`.
- Reserve `--skip-staging-gate` for an explicit production decision.
- Recovery skips only the health gate.
- Frozen storage still needs the [frozen writer procedure](#frozen-writer).

1. Prepare the checkout and staging proof.

2. Ship a fix when health is unavailable or blocks deployment:

   ```console
   $ scripts/registry/deploy.sh "$env" --yes --recover
   ```

3. Review the recovery warning.

4. Type `recover staging` or `recover production`.

## Cost controls and publishing pause

Set billing alerts and rate limits before opening the registry to publishers.

> [!WARNING]
> Cloudflare has no hard spend cap.

- Route both alerts to an attended address.
- **Either alert fires.** Review requests, CPU usage, Durable Object usage, and R2 usage.

1. In the zone dashboard, add a **Security > WAF > Rate limiting rules** rule for the registry hostnames.

2. Match these requests:

   | Method | Path |
   | --- | --- |
   | `POST` | `/v1/publish` |
   | `POST` | `/v1/yank` |
   | `POST` | `/v1/unyank` |
   | `POST` | Paths starting with `/v1/operator/`, including signed operator requests. |
   | `GET` | `/v1/health` |

3. Count by client IP.

4. Set a blocking response after a burst limit the plan supports.

5. Test the rule on staging before applying it to production.

- The Worker also enforces service-level daily quotas.

**Pause and resume publishing**

**Pause publishing:**

```console
$ scripts/registry/kill-switch.sh on "$env"
```

**Resume publishing (deletes the secret; confirm Wrangler's prompt if it appears):**

```console
$ scripts/registry/kill-switch.sh off "$env"
```

**Check the effective state:**

```console
$ scripts/registry/kill-switch.sh status "$env"
```

- Turning the switch on writes a Workers secret and takes effect without a code deploy.
- The pause covers publishes, hold release, owner yanks, and owner unyanks.
- Operator takedowns and scheduled re-signing continue during a pause.
- Edge caching can delay health updates by up to 30 seconds.
- The deploy and status scripts print the `Age` header in seconds when present.
- **For a hard stop,** disable the custom domain or route in the dashboard. This also cuts off public reads and operator requests.

## Backup and rollback

Back up the index and private state export, or roll back the Worker deployment.

> [!WARNING]
> Use a private destination outside Git. Restrict access to the export because it contains holds and workflow pins.

Run the backup:

```console
$ scripts/registry/backup.sh "$env" "$backup_dir"
```

- The script compares the snapshot with the digest in `meta.json`.
- It downloads every listed file over HTTPS.
- It checks each file's SHA-256 and length.
- It tries today's UTC date, then yesterday's, for the private state export.
- It keeps the backup in a `.partial` directory until all checks complete.

| Option | Effect |
| --- | --- |
| `--date YYYY-MM-DD` | Select an older export still retained in R2. Defaults to today, then yesterday, in UTC. |

These limits apply to the public files in the backup.

| Public backup limit | Maximum |
| --- | --- |
| Listed files | 10,000 |
| Size per file | 16 MiB |
| Total across listed files | 512 MiB |

**Roll back the Worker**

- Rollback leaves R2 data and Durable Object storage in place.
- Whether Cloudflare restores earlier secret values is unverified.

1. From the Worker configuration directory, roll back the deployment:

   ```console
   $ wrangler rollback --env "$env"
   ```

2. **Repeat the ceremony's `ONLINE_KEY_SEED` secret step with a valid, non-revoked seed matching the selected version's key ID.**

3. Check the publishing switch:

   ```console
   $ ../../scripts/registry/kill-switch.sh status "$env"
   ```

4. Reapply the intended switch setting.

5. Review the GitHub secrets.

6. Check the served serial and index with a pinned client.

7. Check the served serial and index with the external mirror.

## Frozen writer

Recover by repairing the indexed R2 objects before asking the writer to recheck them.

- There is no Durable Object import or restore command.

| Action | Purpose |
| --- | --- |
| `reject-hold` | Discard an existing hold. |
| `clear-pin` | Remove an existing workflow pin. |
| `unfreeze` | Recheck the repaired index. The writer stays frozen when the store still disagrees with the index. |

1. Pause publishing.

2. Compare the mirror's last known good signed metadata and snapshot with the current R2 objects.

3. Use the backups to reconstruct the R2 objects manually in the Cloudflare dashboard.

4. **Keep package files, hints, snapshot, and metadata consistent.**

5. **Preserve the index serial floor clients have seen.**

6. Use the dated export to identify previous pins and holds.

7. Send `unfreeze` with body `{}` and one signature using the [operator procedure](#operator-requests-and-takedowns).

8. Confirm that `/v1/health` reports `"frozen":false`.

9. Confirm that a pinned client can read the index.

10. Confirm that scheduled maintenance succeeds.

11. Turn the kill switch off.

## Expiry and mirror alerts

Enable the external mirror workflow and its alerts before launch.

- See [mirror setup and verification](registry-mirror.md) and [alert thresholds](registry-mirror.md#respond-to-an-alert).
- Investigate failed verification or fetches.
- Hourly maintenance retries stale metadata.
- Daily maintenance normally refreshes the metadata.
- Use the [key list refresh procedure](registry-keys.md#refresh-the-key-list) before the key list expires.

## Operator requests and takedowns

Sign the exact request body and send it before the ten-minute window closes.

| Shell variable | Value |
| --- | --- |
| `action` | Action name. |
| `operator_a` | Configured key ID for the primary custodian. |
| `operator_b` | Configured key ID for the second custodian. |
| `seed_a` | Primary custodian's private seed on their signing machine. |
| `pub_a` | Primary custodian's tagged public-key file on the assembly machine. |
| `pub_b` | Second custodian's tagged public-key file on the assembly machine. |

> [!WARNING]
> Each custodian signs on their own machine using their own private seed.

1. Save the exact JSON body as `body.json` in a private directory.

2. Set the shell variables for the request.

3. Create a fresh UTC timestamp:

   ```console
   $ issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)
   ```

4. Create a fresh nonce:

   ```console
   $ nonce=$(openssl rand -hex 16)
   ```

5. Choose a new path for each `--out` file.

6. Sign as the primary custodian:

   ```console
   $ registry-tools operator-sign --deployment-id "$env" --key-id "$operator_a" \
     --seed "$seed_a" --action "$action" --body body.json \
     --issued-at "$issued" --nonce "$nonce" --out sig-a.json
   ```

7. **Transfer or redaction.** Share the exact body, deployment ID, original `issued`, and `nonce` with the independent custodian.

8. **Transfer or redaction.** Have the independent custodian sign with their key ID, their seed, and `--out sig-b.json`.

9. Bring the signature files back for assembly.

10. [Select the public host](#select-the-public-host).

11. Assemble the request with the original body, action, timestamp, and nonce.

    - **Two signatures.** Add `--sig sig-b.json --operator-key "$operator_b:$pub_b"` to the assembly command.

    Assemble the request:

    ```console
    $ registry-tools operator-assemble --deployment-id "$env" --operator-key "$operator_a:$pub_a" \
      --action "$action" --body body.json --issued-at "$issued" --nonce "$nonce" \
      --sig sig-a.json --out request.json
    ```

12. Send the request before the ten-minute window closes:

    ```console
    $ curl -fsS -H 'Content-Type: application/json' --data-binary @request.json \
      "https://$KS_REGISTRY_HOST/v1/operator/$action"
    ```

**Takedowns**

1. Record the report.

2. Record the package version.

3. Choose the action and body fields from the table below.

4. Send the signed request.

5. Verify the updated signed index.

6. Tell the reporter and package author what changed.

| Action | When to use it and what to send |
| --- | --- |
| `malware-yank` | Confirmed malicious version. Send `key` (full `owner/name`), `version`, and `reason`. |
| `delist` | Remove the entire package from search and short-name resolution. Send `key` and `reason`. |
| `transfer` | Verify ownership evidence first. Send `key`, numeric `owner_id` and `repo_id`, and `reason`. Collect two signatures. |
| `redact` | **Only for exposed secrets or a legal demand.** Send the indexed package file as `path` and the entire replacement JSONL text as `replacement`. Collect two signatures and follow the [redaction constraints](registry-service.md#operator-actions). |

## Leaked credentials

Follow the recovery procedure for the exposed credential.

**Online signing key**

- The replacement secret takes effect before the ID update.
- Signing fails until the secret and ID match.
- A daily failure during that mismatch blocks regular deployment for two hours.
- There is no manual re-sign action.
- For existing metadata, the hourly job re-signs only after 24 hours of age.
- Clients may reject the old signature until the 04:00 UTC daily run.

1. **Compromised signer still serves traffic.** Pause publishing or disable the route.

2. Compare the last verified serial with the mirror.

3. **Revoke the exposed key using a higher-serial list.** See the [revocation ceremony](registry-keys.md#revoke-an-online-key).

4. **Set the new `ONLINE_KEY_SEED`.**

5. Commit the matching `ONLINE_KEY_ID`.

6. **Production.** Supply the matching `KS_STAGING_PROVEN` or explicitly use `--skip-staging-gate`.

7. Deploy the matching ID. Use `--recover` and its recovery phrase if a daily failure would block this fix.

8. Check the new signature with a pinned client before resuming service.

9. Record the affected window.

10. Notify clients.

**GitHub API token or OAuth app secret**

1. Pause publishing.

2. **Revoke the exposed value at GitHub.**

3. **Generate a replacement for the affected environment.**

4. **From the registry Worker configuration directory, enter the replacement at the matching prompt.**

   For the GitHub API token:

   ```console
   $ wrangler secret put GITHUB_API_TOKEN --env "$env"
   ```

   For the OAuth app secret:

   ```console
   $ wrangler secret put OAUTH_CLIENT_SECRET --env "$env"
   ```

5. Redeploy the verified configuration.

6. Test the affected GitHub flow.

7. Review the publish and hold records.

8. Resume publishing.

## Script refusal conditions

Each script checks its preconditions before changing the selected environment.

- All scripts reject a `KS_REGISTRY_HOST` that differs from the selected environment's tracked public host.

**Deploy**

| Case | Result |
| --- | --- |
| Dirty tree | Refuses. |
| Production | Requires local `main` at the current `origin` main tip, plus staging proof or an explicit override. |
| Staging | Requires HEAD on a remote-tracking branch. |
| Default invocation | Dry run. Deployment requires `--yes` and the exact confirmation phrase. Piped input can supply it. |
| Checkout changes while waiting for confirmation | Aborts. |
| Frozen writer, recent unresolved cron failure, or invalid health | Blocks normal deployment. |
| `--first` | Allows an unreachable host for the first deployment. Refuses if the host responds. Off by default. |
| `--recover` | Skips only the health check. Uses the recovery phrase. Off by default. |

**Bootstrap**

- Without `--yes`, `bootstrap.sh` prints its plan.
- Actual bootstrap requires a terminal and the typed environment name.
- It requires an unchanged Worker configuration.
- **Every Wrangler secret prompt must succeed.**

**Publish keys**

| Case | Result |
| --- | --- |
| Selected Worker overlay | The script verifies the candidate against it. |
| Root pins missing or mismatched | Blocks upload. |
| Keys expired or invalid | Blocks upload. |
| Candidate serial at or below the live list | Blocks upload. |
| Valid candidate with less than 21 days left | Warns. |
| Live list unreachable | **Compare serials with deployment records.** Supply `--live-list-unreachable` to continue. Off by default. |

- Review every check before typing the environment name.
- After confirmation, the script rechecks the keys file, Worker configuration, and live serial.
- **Serialize key uploads for each environment.**

**Kill switch**

- `on` and `off` require typing the environment name.
- Both actions omit `--yes` and health preflight so the switch remains usable in emergencies.
- `status` checks the deployment ID and pause state from health.

**Backup**

`backup.sh` refuses these cases:

- Destination inside Git.
- Existing backup folder.
- Invalid or oversized snapshot.
- Mismatched bytes.
- Unavailable state export.

> [!WARNING]
> Remove an abandoned `.partial` directory only after confirming no backup is still using it.

## Staging proof

Run the staging proof after [first deployment](#first-deployment) and owner approval.

- Follow the [owner checklist](registry-staging-checklist.md) to prepare the sample.
- Merge PR 144 and deploy a commit containing its search fix before starting.
- The runner checks the recorded deployment revision for that commit before a full run or takedown.
- Health verifies the environment ID and writer state.
- Record the Git SHA from the deployment itself because health omits it.
- Start after the first signed metadata is available and staging health returns HTTP 200.
- **Health reports the daily job has yet to run.** Wait for 04:00 UTC.
- Start from the unlisted [sample repository template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample).
- **Use a disposable public sample.** Takedown changes its staging registry record permanently.
- Push the sample commits to the default branch before pushing the matching tags.
- Push the tags one at a time.

| Tag | When to push |
| --- | --- |
| `v0.1.0` | Before the OIDC step. This starts the OIDC workflow. |
| `v0.1.1` | At the prompt before `device`. |
| `v0.1.2` | At the prompt before the takedown publish. |
| `release/0.2.0` | At the prompt before `slash-tag`. |

**Required tools**

- Python 3.11 or later.
- curl 7.76 or later.
- Git.
- An authenticated Wrangler session.

> [!WARNING]
> Run this staging-only drill with both custodians present and their approval.
> Keep their keys on separate private media except during this agreed exercise.

- Set `operator_media` to a dedicated, private, operator-only directory outside Git.
- **Never point `KS_OPERATOR_KEY_DIR` at the ceremony's staging directory.** It also contains root and online seeds.
- Put these files in the dedicated directory:

  - `staging-operator-primary.seed`
  - `staging-operator-custodian.seed`
  - Their corresponding tagged `.pub` files.

**Prepare and run the proof**

1. Build the client at the deployed revision:

   ```console
   $ cargo build --locked --bin ks
   ```

2. Build the registry tools at the deployed revision:

   ```console
   $ cargo build --locked -p registry-tools
   ```

3. Set the client path:

   ```console
   $ export KS_KS="$PWD/target/debug/ks"
   ```

4. Set the recorded staging revision:

   ```console
   $ export KS_STAGING_REF="$deployed_staging_sha"
   ```

5. Set the registry tools path:

   ```console
   $ export KS_REGISTRY_TOOLS="$PWD/target/debug/registry-tools"
   ```

6. Set the staging public pins:

   ```console
   $ export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"
   ```

7. Set the staging OAuth client ID:

   ```console
   $ export KS_STAGING_OAUTH_CLIENT_ID="$staging_oauth_client_id"
   ```

8. Set the path to the dedicated operator media:

   ```console
   $ export KS_OPERATOR_KEY_DIR="$operator_media"
   ```

9. Select the disposable sample:

   ```console
   $ sample=doyled-it/knacksack-registry-sample
   ```

10. Select the work directory:

    ```console
    $ work=docs/superpowers/registry-live
    ```

11. Create the work directory:

    ```console
    $ mkdir -p "$work"
    ```

12. Plan the proof without making changes:

    ```console
    $ scripts/registry/staging-proof.sh --dry-run staging "$sample" "$work/plan.md"
    ```

13. Start the live proof after owner approval:

    ```console
    $ scripts/registry/staging-proof.sh staging "$sample" "$work/registry-live.md"
    ```

- **Local sample checkout.** Pass its path in place of `"$sample"` to read its GitHub origin.
- The proof uses scratch clones and projects.
- It isolates every `ks` invocation from the real home.
- It uses no agent CLI.
- The transcript records each command's output, exit status, and any redacted device prompt.

| OIDC case | Result |
| --- | --- |
| `gh` installed | The runner watches the first tag's workflow and checks its exit status. |
| `gh` absent | The runner still checks the version through the signed index. |
| GitHub has yet to list the workflow run | Wait for it to appear, then retry the OIDC step. |

**Respond to prompts**

1. Open the device verification URL at each device-flow prompt.
2. Enter the code printed on the terminal. **Keep device codes on the terminal.**
3. **Type `takedown staging` only to authorize the permanent malware yank and delist.**
4. Type `staging` when the kill-switch script requests confirmation for each change.
5. **Wrangler asks for confirmation.** Complete its prompt on the terminal.

**Expected results**

| Check | Result |
| --- | --- |
| Ordinary yank | Blocks new resolutions of the exact version. An existing lock can still sync with a warning. |
| Malware yank | Must block both new resolutions of the exact version and sync from an existing lock. |
| Kill switch | `POST /v1/publish` returns HTTP 503 with `publish_disabled`. The drill then restores publishing. |
| `release/0.2.0` | The current client's local tag-to-version check refuses the tag. GitHub's slash-tag lookup remains unexercised. |

**Interrupted kill-switch drill**

1. Check the switch state:

   ```console
   $ scripts/registry/kill-switch.sh status staging
   ```

2. **Publishing still paused.** Turn the switch off:

   ```console
   $ scripts/registry/kill-switch.sh off staging
   ```

**Retry a step**

- Use a fresh output path for each invocation.
- Every live invocation checks staging health before the selected step.
- **Retries.** Use a transcript path in the same directory to reuse the pre-takedown lock in `.staging-proof-locks/`.
- Preserve the first failure.

| Option | Default and effect |
| --- | --- |
| `--dry-run` | Off by default. Use it to plan the proof. |
| `--only` | Runs all steps by default. Pass one step name from the table to select it. |

| Step | Retry behavior |
| --- | --- |
| `health` | Run the health step. |
| `oidc` | Run the OIDC step. |
| `install` | Run the install step. |
| `device` | Run the device step. |
| `yank` | If interrupted before unyank, checks the signed index and resumes at unyank. Run the full yank step again for refusal or locked-install evidence. |
| `takedown` | Reads the signed index before writing and resumes from that state. Requires the saved lock before delisting. |
| `takedown-check` | Repeats client checks without publishing or signing. |
| `kill-switch` | Run the kill-switch drill. |
| `slash-tag` | Run the slash-tag step. |

Retry OIDC, recheck takedown, or rerun the kill-switch drill:

```console
$ scripts/registry/staging-proof.sh --only oidc staging "$sample" "$work/oidc-retry.md"
$ scripts/registry/staging-proof.sh --only takedown-check staging "$sample" "$work/takedown-check.md"
$ scripts/registry/staging-proof.sh --only kill-switch staging "$sample" "$work/kill-switch.md"
```

### Gate G evidence

Review the output for private data before adding the verified transcript to `docs/proof/registry-live.md`.

> [!WARNING]
> Keep seed files, device codes, and signed operator request files out of the evidence.

**Attach to the pull request**

- Verified transcript.
- Any retry transcripts.
- Deployed commit SHA.
- Sample Actions run link.
- Frozen-writer drill health, repair, and recovery results.

- **Expected result missing.** Mark the gate incomplete.
- **Client refuses the tag locally.** Record GitHub's slash-tag lookup as unexercised.

### Frozen-writer drill

Use the staging bucket and an agreed maintenance window that covers the daily 04:00 UTC run.

- Wait for the sample publish and all automated proof steps to finish.

1. Pause publishing in staging:

   ```console
   $ scripts/registry/kill-switch.sh on staging
   ```

2. Verify that health reports the staging deployment and `paused: true`.

3. **Download the exact original bytes of `v1/p/doyled-it/knacksack-registry-sample.jsonl` from staging R2 to private scratch.**

4. Record its SHA-256.

5. Verify the digest against the signed snapshot.

6. **Keep the backup until you verify recovery.**

7. **In the staging R2 dashboard, replace only that object with a file containing the seven ASCII bytes `damaged`.**

8. **Leave keys, metadata, and snapshot intact.**

9. Wait for the scheduled consistency check.

10. Save the health response reporting `frozen: true` and HTTP 503.

11. **Check misses the window.** Restore the original bytes before ending the window.

12. Upload the exact original bytes to the same object.

13. Compare its SHA-256 with the saved digest.

14. Send signed `unfreeze` with body `{}` using the [operator procedure](#operator-requests-and-takedowns).

15. Verify that health reports `frozen: false`.

16. Verify that the pinned client reads the index.

17. **Keep publishing paused until the next successful daily maintenance run clears the drill failure.**

18. Confirm that health reports `last_cron_failure: null` after the daily run.

19. Turn off the kill switch:

    ```console
    $ scripts/registry/kill-switch.sh off staging
    ```

20. Verify that health returns HTTP 200 after the edge cache refreshes.

- A re-sign alone leaves `index_inconsistent` recorded, so health still returns HTTP 503.
- Allow up to 24 hours for the next daily run.
- Expect mirror failure emails during this window.
- The native test `operator_unfreeze_requires_a_consistent_repaired_store` exercises this object change and recovery against a memory store.

### Gate S screenshots

Capture each page at 1280 px and 390 px, once in light mode and once in dark mode.

- `/`
- `/status`
- `/.well-known/security.txt`

1. Save local captures under `docs/proof/registry-live-shots/`.
2. Keep the directory out of Git.
3. Attach all 12 screenshots to the pull request.
