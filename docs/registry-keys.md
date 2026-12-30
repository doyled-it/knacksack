<!-- diataxis: reference -->

# Registry keys and ceremonies

Use separate keys, key lists, and deployment IDs for staging and production.

| Key | Purpose | Custody and lifetime |
| --- | --- | --- |
| Root | Signs `v1/keys.json`. Clients pin the public key and the service uses the public key to verify the list. | Keep the seed on offline media. Each key list expires 180 days after signing. Root rotation requires a client release. |
| Online | Signs `meta.json`, which authenticates the snapshot. | The Worker receives the seed as `ONLINE_KEY_SEED`. The new public key is valid for 120 days. Rotate at 90 days to give the deployment time to switch. |
| Operator primary | Signs operator requests for one deployment. | Keep the seed with the primary custodian. |
| Operator offline backup | Provides a second signature during recovery or when needed for a two-signature action. | Keep the seed offline and separate from the primary. |
| Operator second custodian | Provides an independent operator signature. | Give the seed to the second custodian. |

> [!WARNING]
> Keep a verified offline backup of each root seed apart from the signing copy.
> Keep root seeds out of Git, CI, the Worker, logs, and network transfers.

- Give the operator backup separate offline custody.
- Service configuration holds only public root and operator keys.
- See [what the root signs](registry-index.md#keysjson) and [operator envelopes and thresholds](registry-service.md#operator-actions).

## Workstation setup

Build the native tools:

```console
$ cargo build -p registry-tools --locked
```

| Tool | Override | Default |
| --- | --- | --- |
| Registry tools | `KS_REGISTRY_TOOLS` | `registry-tools` on `PATH`. |
| jq | `KS_JQ` | `jq` on `PATH`. |
| Wrangler for online seed uploads | `KS_WRANGLER` | `wrangler` on `PATH`. |

- The script prints the resolved executables, including Git.
- Use a Unix shell and GNU or BSD `date`.

> [!WARNING]
> Set `KS_REGISTRY_KEYS_DIR` to a private directory on offline signing media, outside any Git repository.
> This includes bare repositories and dotfiles repositories rooted at your home directory.
> Keep the directory and its parents under trusted custody.

**Directory guard**

- It checks ancestor `.git` entries.
- It checks the canonical path.
- It asks Git when available and ignores inherited `GIT_*` settings.
- An unexpected Git error causes refusal.
- Undiscoverable Git configurations and other version control systems are outside the check.
- It checks Unix permission bits.
- The script uses a separate subdirectory for each environment.
- It requires the exact environment name before writing.

Generate a key pair:

```console
$ registry-tools gen-key --id <key-id> --out <dir>
```

| Output | Contents and use |
| --- | --- |
| `.seed` | Base64 seed. File mode `0600`. |
| `.pub` | Tagged `ed25519-public:<base64>` value for public-file arguments. |

- Generation and key-list signing reject public values matching local seeds.
- This check covers seeds in the same directory or directly inside `KS_REGISTRY_KEYS_DIR`.
- Use untagged base64 public values in client pins and the signed JSON.
- The examples use staging.
- Run the examples from the repository root with the key directory outside it.
- **Staging.** The deployment ID is `staging`.
- **Production.** Repeat the full procedure with `production` as the deployment ID and its own custody.

## Initialize an environment

> [!WARNING]
> The script prints a Wrangler upload command with stdin redirected from the online seed file.
>
> **To upload during initialization, only when the deployment context is ready,** add `--run-wrangler` to the initial command.
>
> **Upload fails.** Run the printed retry command manually because `init` refuses an already installed list.

1. Start the ceremony:

   ```console
   $ scripts/registry/ceremony.sh init staging
   ```

2. Type `staging`.
3. **Back up the root.**
4. **Distribute the operator seeds to their custodians.**
5. Record the public keys and deployment ID.
6. Apply the printed service fragment for `root_keys`, `operator_keys`, and `transfer_threshold`.
7. Configure root pins using the separate client fragment.
8. Put the local `staging/keys.json` at `v1/keys.json`.
9. **Transfer only the online seed to the authorized deployment workstation or secret store.**
10. Publish signed metadata with the deployed online key.
11. Verify the served key list and metadata with a pinned client.

- Initialization generates one root key, one online key, and three operator keys.
- It signs and verifies the initial list at serial 1.

| Option | Default and effect |
| --- | --- |
| `--run-wrangler` | Off by default. Installs the verified local list before uploading the online seed. |

## Rotate the online key

1. At 90 days, compare the current public key-list serial with the serial on the signing media.
2. Generate the new key and list:

   ```console
   $ scripts/registry/ceremony.sh rotate-online staging
   ```

3. Type `staging`.
4. Publish the higher-serial list at `v1/keys.json`.
5. Verify the published list with the pinned root.
6. **Set the new `ONLINE_KEY_SEED` with the printed stdin redirection.**
7. Have the service re-sign the index.
8. Verify that served metadata names the new key.
9. Verify the served metadata with a client.
10. **Retire the old seed under the custody policy.**

- The new list includes the new key.
- It retains each unexpired key with its existing validity window.
- The ceremony warns when an active online key has less than 30 days left.
- An old delegation ends at its existing `not_after`.
- The next ceremony omits expired entries.

## Refresh the key list

Verify the local or served list with the deployment's pinned public root.

To verify a local staging list:

```console
$ root_public=$(cat "$KS_REGISTRY_KEYS_DIR/staging/staging-root.pub")
$ registry-tools verify-keys \
  --root "staging-root:${root_public#ed25519-public:}" \
  --file "$KS_REGISTRY_KEYS_DIR/staging/keys.json"
```

- Verification prints the whole days remaining.
- **Less than 21 days remain.** The command warns and exits 3.
- Schedule a reminder for 21 days before expiry.

1. **List still current.** Refresh its expiry:

   ```console
   $ scripts/registry/ceremony.sh resign-keys staging
   ```

2. Type `staging`.
3. Publish the verified, higher-serial list.
4. Rotate any online key due for replacement on its own schedule.

- Re-signing preserves online key validity windows.
- Keep the signing media's copy in step with the published list.
- The ceremony advances the verified local serial and never reads the served serial.

| Recovery case | Action or result |
| --- | --- |
| List expired | `verify-keys --allow-expired` still checks the root signature, reports expiry, and exits 0 for an otherwise valid list. |
| Ceremony recovery | `rotate-online`, `resign-keys`, and `revoke-online` use this verification mode. |
| No unexpired online keys remain | Run `rotate-online`. |
| Local list missing | Recover the latest authenticated list from deployment records first. |

These options control key signing and verification:

| Option | Default and requirement |
| --- | --- |
| `--initial` | Off by default. Required for `sign-keys` at serial 1. |
| `--current <keys.json>` | No default. Required for `sign-keys` above the verified current serial. |
| `--allow-expired` | Off by default. Lets `verify-keys` accept an otherwise valid expired list. |
| `--now` | Hidden in `sign-keys` and `verify-keys`. For test fixtures with `KS_REGISTRY_TOOLS_TEST_CLOCK=1`. Otherwise the tools use the current clock. |

| Limit | Maximum or requirement |
| --- | --- |
| Serial | 9,007,199,254,740,991 |
| Key list expiry | Within 180 days. |
| Online key validity window | At most 120 days. Must end by the list's expiry. |
| Online window start | At most five minutes ahead of the signing clock. |

- The signing command prints each expiry.
- The ceremony uses the workstation's UTC clock.

## Revoke an online key

The script defaults to the latest locally generated online key.

> [!WARNING]
> Identify the leaked key by ID from verified records and specify it explicitly.

1. Contain the incident by stopping writes or taking the compromised signer out of service.
2. **Use the trusted offline root and intact signing records.**
3. Compare the previous local serial with the served serial.
4. Revoke the affected key:

   ```console
   $ scripts/registry/ceremony.sh revoke-online staging --key-id staging-online-2
   ```

5. Type `staging`.
6. Publish the revoked list at `v1/keys.json`.
7. **Switch the online secret with the printed stdin redirection.**
8. Re-sign the index.
9. Confirm the revoked key is absent.
10. Confirm that the new metadata verifies.
11. Confirm that affected clients can refresh.
12. Report the key ID, affected window, and remediation through the registry's incident communication channels.
13. **Handle the compromised seed under the incident evidence policy.**

- The ceremony omits the affected key and adds a replacement with a new ID.
- Coordinate the list, secret, and signature changes so the served metadata verifies against the new list.
- During the switch, clients may reject metadata still signed by the revoked key.

## Rotate the root

1. Display the release procedure:

   ```console
   $ scripts/registry/ceremony.sh root-rotation
   ```

2. Generate a root with a new key ID:

   ```console
   $ registry-tools gen-key --id staging-root-2 --out "$KS_REGISTRY_KEYS_DIR/staging"
   ```

3. **Verify the root backup.**
4. Release a client that pins both roots.
5. Configure the service with both public roots.
6. Give clients time to upgrade before switching the list's signer.
7. **Sign with the new root ID and seed, the next serial, and the intended online keys and validity windows.** Use `registry-tools sign-keys`.
8. Verify the new list against the distributed pin.
9. Publish it.
10. **Keep the matching root key files and updated `keys.json` on the environment's signing media.**
11. After the transition, release clients that remove the old public root.
12. Update service configuration to remove the old public root.
13. **Retire the old seed under offline custody.**

| Signing option | Requirement |
| --- | --- |
| `--current <keys.json>` | Supply the current list. |
| `--root <id>:<base64>` | Supply the old public pin to verify the current list. |

## Operator request files

Follow the [operator request procedure](registry-deploy.md#operator-requests-and-takedowns).

1. Each signer checks the exact JSON body file, deployment ID, action, timestamp, and nonce before signing.
2. Run `registry-tools operator-sign` once per custodian.
3. Pass the same body, action, timestamp, and nonce to `registry-tools operator-assemble`.
4. Include each returned signature file in the assembly.

- The signer prints the envelope fields and body SHA-256 to stderr.
- See [operator actions](registry-service.md#operator-actions) for action names, thresholds, timestamp checks, and nonce reuse rules.

| Assembly option | Default and use |
| --- | --- |
| `--deployment-id` | No default for local verification. Supply it to verify signatures locally. |
| `--operator-key <id>:<pubfile>` | No keys by default. Supply one public key per signature for local verification. |

**Interrupted ceremonies**

- **Interrupted before writing the list.** Retry with the same current list and key directory.
- The script reuses a pair only after checking that the private seed matches the public file.
- **Partial pair or leftover ceremony lock.** Verify no ceremony is active before reconciling the files on the signing media.
