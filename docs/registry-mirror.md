<!-- diataxis: how-to -->

# Set up the public registry mirror

The mirror keeps the registry's signed metadata, key list, and snapshot in Git history outside the hosting account. A scheduled Action pulls them over HTTPS and verifies the signatures against pinned public roots before committing them. Keep the mirror's `main` history intact so each run can compare against the last recorded serial.

## Configure the mirror

1. Create the public GitHub repository `doyled-it/knacksack-registry-mirror` with `main` as its default branch.
2. Copy the contents of [the mirror template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-mirror), including the hidden `.github` directory, into the repository root.
3. In **Settings → Secrets and variables → Actions → Variables**, add the repository variable `REGISTRY_URL` with the registry's HTTPS base URL, for example `https://registry.example.org`. The workflow needs only public reads from the registry.
4. Put the registry's pinned root public keys in `pinned-roots.txt`, one `key_id:base64` pair per line. Use the base64 public value from the trusted client pin or the [root key ceremony](registry-keys.md). Leave the signing seed on its offline media.
5. In `.github/workflows/mirror.yml`, set `KNACKSACK_REF` to the full commit SHA of a knacksack release that includes `verify-meta` and `scripts/registry/mirror-check.sh`. Commit the template and pins to `main`.
6. Create an active branch ruleset for `main` that blocks force pushes and restricts deletions. Allow normal fast-forward commits from the workflow token by granting it write access to repository contents and leaving direct updates to `main` available to it.
7. Enable GitHub Actions failure email notifications for the account responsible for the scheduled runs.
8. In **Actions**, open **Mirror registry** and select **Run workflow** on `main` to trigger `workflow_dispatch`. Check for the verification report and a commit containing `v1/meta.json`, `v1/keys.json`, and `v1/snapshot.json`. Run it again to confirm unchanged bytes produce no new commit.

The mirror preserves the exact served bytes. Verification covers the signed fields in `meta.json` and `keys.json` and the full snapshot digest. Extra fields in the metadata and key list are unsigned and may contain text supplied by the registry host. The checker limits each of those two files to 64 KiB.

## Respond to an alert

Open the **Verify and record** step of the failed run. A warning has exit code 3. The job records verified files before it reports failure and keeps failing on each 30-minute run until the warning clears. A rejected check has exit code 1 and leaves the last verified commit in place. GitHub disables scheduled workflows in public repositories after 60 days without repository activity. If runs stop appearing, check the workflow's status in Actions. A stopped workflow cannot report its own inactivity.

| Alert | What to do |
| --- | --- |
| Metadata expires in less than 12 hours | Check the daily `resign` job and the active online key. Repair the job and confirm that a fresh signed `meta.json` is served. |
| Metadata was generated more than 30 hours ago | Check the most recent successful `resign` run and compare the origin and mirror timestamps. The signed `generated_at` measures freshness independently of publish activity. |
| The serial fell below the last mirrored serial | Compare the origin's serving state and writer logs with the last verified mirror commit. Resolve the rollback at the origin and confirm that the served serial has recovered before changing anything in mirror history. |
| The key-list serial fell below the last mirrored key-list serial | Restore the latest verified root-signed key list at the origin. Check the deployment record for the latest published list and any revoked keys. |
| A serial was reused with different signed content | Compare the served document with the last mirrored copy. Inspect the writer or key ceremony history and publish the intended content with a higher serial. |
| The key list expires in less than 21 days | Use the [key-list refresh procedure](registry-keys.md#refresh-the-key-list) to sign and publish a higher-serial list. Confirm the active online key remains valid. |
| The online key that signed `meta.json` expires in less than 30 days | Follow the [online key rotation procedure](registry-keys.md#rotate-the-online-key). If the list already includes a later-expiring key, switch the writer to it and confirm that the next `meta.json` names it as the signer. |
| The registry cannot be reached or its health response is invalid | Check `REGISTRY_URL`, DNS, TLS, and the deployment's service logs. Rerun the Action after restoring service. |
| A signature, key window, expiry, file format, or snapshot digest fails verification | Check the pins against the trusted ceremony record, then inspect the files served by the registry. Restore a complete signed set and rerun the Action. |
| The writer is frozen | Inspect the service's consistency result and repair the index before running `unfreeze`. Follow the [service operator procedure](registry-service.md#operator-actions). |

To run a check by hand, build `registry-tools` from the pinned source and put it on `PATH`. The checker requires curl 8.4 or newer and `jq`. Run it from the mirror root to verify against the files in `v1/` and update them on success or warning. To check without changing the checkout, pass a scratch directory containing a copy of `v1/` instead.

```sh
sh ../knacksack/scripts/registry/mirror-check.sh https://registry.example.org pinned-roots.txt v1
```
