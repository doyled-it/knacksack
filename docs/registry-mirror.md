<!-- diataxis: how-to -->

# Set up the public registry mirror

The mirror keeps the registry's signed metadata, key list, and snapshot in Git history outside the hosting account. A scheduled Action pulls them over HTTPS and verifies the signatures against pinned public roots before committing them. Keep the mirror's `main` history intact so each run can compare against the last recorded serial.

## Configure the mirror

1. Create the public GitHub repository `doyled-it/knacksack-registry-mirror` with `main` as its default branch.
2. Copy the contents of [the mirror template](registry-mirror/), including the hidden `.github` directory, into the repository root.
3. In **Settings → Secrets and variables → Actions → Variables**, add the repository variable `REGISTRY_URL` with the registry's HTTPS base URL, for example `https://registry.example.org`. The workflow needs only public reads from the registry.
4. Put the registry's pinned root public keys in `pinned-roots.txt`, one `key_id:base64` pair per line. Use the base64 public value from the trusted client pin or the [root key ceremony](registry-keys.md). Leave the signing seed on its offline media.
5. In `.github/workflows/mirror.yml`, set `KNACKSACK_REF` to the full commit SHA of a knacksack release that includes `verify-meta` and `scripts/registry/mirror-check.sh`. Commit the template and pins to `main`. Allow the repository's workflow token to write contents to that branch.
6. Enable GitHub Actions failure email notifications for the account responsible for the scheduled runs.
7. In **Actions**, open **Mirror registry** and select **Run workflow** on `main` to trigger `workflow_dispatch`. Check for the verification report and a commit containing `v1/meta.json`, `v1/keys.json`, and `v1/snapshot.json`. Run it again to confirm unchanged bytes produce no new commit.

## Respond to an alert

Open the **Verify and record** step of the failed run. A warning has exit code 3. The job records verified files before it reports failure. A rejected check has exit code 1 and leaves the last verified commit in place.

| Alert | What to do |
| --- | --- |
| Metadata expires in less than 12 hours | Check the daily `resign` job and the active online key. Repair the job and confirm that a fresh signed `meta.json` is served. |
| Metadata was generated more than 30 hours ago | Check the most recent successful `resign` run and compare the origin and mirror timestamps. The signed `generated_at` measures freshness independently of publish activity. |
| The serial fell below the last mirrored serial | Compare the origin's serving state and writer logs with the last verified mirror commit. Resolve the rollback at the origin and confirm that the served serial has recovered before changing anything in mirror history. |
| The key list expires in less than 21 days | Use the [key-list refresh procedure](registry-keys.md#refresh-the-key-list) to sign and publish a higher-serial list. Confirm the active online key remains valid. |
| The registry cannot be reached or its health response is invalid | Check `REGISTRY_URL`, DNS, TLS, and the deployment's service logs. Rerun the Action after restoring service. |
| A signature, key window, expiry, file format, or snapshot digest fails verification | Check the pins against the trusted ceremony record, then inspect the files served by the registry. Restore a complete signed set and rerun the Action. |
| The writer is frozen | Inspect the service's consistency result and repair the index before running `unfreeze`. Follow the [service operator procedure](registry-service.md#operator-actions). |

To reproduce a check from a local mirror checkout, build `registry-tools` from the pinned source and put it on `PATH`. With `curl` and `jq` installed, run the checker from the mirror root, passing the path to the checker in the pinned source checkout.

```sh
sh ../knacksack/scripts/registry/mirror-check.sh https://registry.example.org pinned-roots.txt v1
```
