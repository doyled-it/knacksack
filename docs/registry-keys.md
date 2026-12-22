<!-- diataxis: reference -->

# Registry keys and ceremonies

Staging and production each use their own keys, key list, and deployment ID. The [registry index format](registry-index.md#keysjson) defines what the root signs. The [service reference](registry-service.md#operator-actions) defines the operator signature envelope and the signature thresholds.

| Key | Purpose | Custody and lifetime |
| --- | --- | --- |
| Root | Signs `v1/keys.json`. Clients pin the public key and the service uses the public key to verify the list. | Keep the seed on offline media. Each key list expires 180 days after signing. Root rotation requires a client release. |
| Online | Signs `meta.json`, which authenticates the snapshot. | The Worker receives the seed as `ONLINE_KEY_SEED`. The new public key is valid for 120 days. Rotate at 90 days to give the deployment time to switch. |
| Operator primary | Signs operator requests for one deployment. | Keep the seed with the primary custodian. |
| Operator offline backup | Provides a second signature during recovery or when needed for a two-signature action. | Keep the seed offline and separate from the primary. |
| Operator second custodian | Provides an independent operator signature. | Give the seed to the second custodian. |

Transfer and redact require two distinct operator signatures. The other supported actions require one. Keep an offline backup of each root seed and verify that it derives the expected public key. Store the backup separately from the signing copy. Keep root seeds out of repositories, CI, the Worker, logs, and network transfers. Put the operator backup under separate offline custody and keep only the public root and operator keys in service configuration.

## Workstation setup

Build the native binary with `cargo build -p registry-tools --locked` and put it on `PATH`. The ceremony uses a Unix shell, `jq`, and GNU or BSD `date`. Point `KS_REGISTRY_KEYS_DIR` at a private directory on the offline signing media, outside every Git work tree. The script uses a separate subdirectory for each environment and requests the exact environment name before it writes. Seed files have mode `0600`.

The examples use staging. For production, repeat the full procedure with `production` and its own custody. The expected deployment IDs are `staging` and `production`. Run the commands below from the repository root, keeping the key directory outside it.

## Initialize an environment

1. Run `scripts/registry/ceremony.sh init staging` and type `staging`. The script generates one root, one online key, and three operator keys. It signs and verifies the initial list at serial 1.
2. Back up the root and distribute the operator seeds to their custodians. Record the public keys and deployment ID. Use the printed service fragment for `root_keys`, `operator_keys`, and `transfer_threshold`, and the separate client fragment to configure root pins.
3. Put the local `staging/keys.json` at `v1/keys.json`. Transfer only the online seed to the authorized deployment workstation or secret store. The script prints the exact stdin pipeline for `wrangler secret put ONLINE_KEY_SEED --env staging`. When the deployment context is set up and you intend to upload during initialization, run the initial command with `--run-wrangler`. This option uploads the online seed after the local list verifies.
4. Publish signed metadata with the deployed online key and verify the served key list and metadata with a pinned client.

## Rotate the online key

1. At 90 days, compare the current public key-list serial with the serial on the signing media. Run `scripts/registry/ceremony.sh rotate-online staging` and type `staging`. The new list includes the new key and retains the unexpired keys with their existing validity windows.
2. Publish the higher-serial list at `v1/keys.json` and verify it using the pinned root.
3. Set the new `ONLINE_KEY_SEED` using the printed stdin pipeline. Have the service re-sign the index and verify that served metadata names the new key and passes client verification.
4. Retire the old seed under the custody policy. An old delegation ends at its existing `not_after`, and expired entries are omitted on the next ceremony.

## Refresh the key list

Verify the local or served list with the deployment's pinned public root. For a local staging list:

```sh
registry-tools verify-keys \
  --root "staging-root:$(cat "$KS_REGISTRY_KEYS_DIR/staging/staging-root.pub")" \
  --file "$KS_REGISTRY_KEYS_DIR/staging/keys.json"
```

The command prints the whole days remaining. It exits 3 and prints a warning when less than 21 days remain. Schedule a reminder for 21 days before expiry. If the list is still current, run `scripts/registry/ceremony.sh resign-keys staging` and type `staging`. Publish the verified, higher-serial list. This refreshes the expiry of the list and preserves the online keys' validity windows. Rotate any online key due for replacement on its own schedule.

Keep the signing media's copy in step with the published list. The ceremony increments the local serial and has no network access for reading the served serial. If the local list is expired or missing, recover the latest authenticated list and serial from deployment records. Use `registry-tools sign-keys` with the next serial and a currently valid replacement key as needed. Verify the result against a pinned root before restoring the local `keys.json` and publishing.

## Revoke an online key

Identify the leaked key by ID from verified records. The latest locally generated online key is the script's default. For an incident, specify the affected ID explicitly.

```sh
scripts/registry/ceremony.sh revoke-online staging --key-id staging-online-2
```

1. Contain the incident by stopping writes or taking the compromised signer out of service. Use the trusted offline root and intact signing records.
2. Compare the previous local serial with the served serial. Run the command and type `staging`. It omits the affected key and adds a replacement with a new key ID.
3. Publish the revoked list at `v1/keys.json`, switch the online secret with the printed stdin pipeline, and re-sign the index. Coordinate these changes so the newly served metadata verifies against the new list. During the switch, clients may reject metadata still signed by the revoked key.
4. Confirm the revoked key is absent, the new metadata verifies, and affected clients can refresh. Report the key ID, affected window, and remediation through the registry's incident communication channels. Handle the compromised seed under the incident evidence policy.

## Rotate the root

Run `scripts/registry/ceremony.sh root-rotation` to display the release procedure. Generate a root with a new key ID outside Git using `registry-tools gen-key --kind root`. Verify its backup and release a client that pins both roots. Configure the service with both public roots and give clients time to upgrade before switching the key list's signer.

Use `registry-tools sign-keys` with the new root ID and seed, the next serial, and the intended online keys and validity windows. Verify the new list against the distributed pin, publish it, and keep the matching root key files and updated `keys.json` on the environment's signing media. After the transition, release clients and update service configuration to remove the old public root. Retire the old seed under offline custody.

## Operator request files

Use `registry-tools operator-sign` once per custodian. Each signer must check the exact JSON body file, deployment ID, action, timestamp, and nonce before signing. Pass the same body, action, timestamp, and nonce to `registry-tools operator-assemble` with each returned signature file. Assembly does not take a seed. The service verifies signatures, checks the ten-minute timestamp window, and rejects reused nonces. See the [operator actions reference](registry-service.md#operator-actions) for action names and thresholds.

If a ceremony was interrupted before it wrote the list, retry with the same current list and key directory. The script reuses a key pair only after checking that the private seed matches the public file. If it reports a partial pair or leaves a ceremony lock, verify no ceremony is active before reconciling those files on the signing media.
