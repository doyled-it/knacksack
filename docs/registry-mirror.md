<!-- diataxis: how-to -->

# Set up the public registry mirror

Mirror the signed registry index in Git outside the hosting account.

- The scheduled Action runs every 30 minutes.
- The Action fetches the files over HTTPS.
- It verifies signatures against pinned roots.
- It records accepted files in protected history.
- Keep `main` history so the workflow can compare serials.

## Configure the mirror

1. Create the public GitHub repository `doyled-it/knacksack-registry-mirror`.
2. Set `main` as its default branch.
3. Copy [the mirror template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-mirror) into the repository root, including the hidden `.github` directory.
4. Open **Settings → Secrets and variables → Actions → Variables**.
5. Set the repository variable `REGISTRY_URL` to the registry's HTTPS base URL, such as `https://registry.example.org`.
6. Write the pinned root public keys to `pinned-roots.txt`, one `key_id:base64` pair per line.
7. Use the base64 public value from the trusted client pin or the [root key ceremony](registry-keys.md).
8. In `.github/workflows/mirror.yml`, set `KNACKSACK_REF` to the full commit SHA of a knacksack release with both tools:

   - `verify-meta`
   - `scripts/registry/mirror-check.sh`

9. Commit the template and pins to `main`.
10. Create an active ruleset for `main`.
11. Block force pushes.
12. Restrict deletions.
13. Give the workflow token write access to repository contents.
14. Keep direct updates to `main` available to the workflow token so it can push normal fast-forward commits.
15. Enable GitHub Actions failure email notifications for the account responsible for scheduled runs.
16. In **Actions**, open **Mirror registry**.
17. Select **Run workflow** on `main` to trigger `workflow_dispatch`.
18. Check the verification report.
19. Check that the first commit contains the following files:

    - `v1/meta.json`
    - `v1/keys.json`
    - `v1/snapshot.json`

20. Run the workflow again to confirm unchanged bytes produce no new commit.

> [!WARNING]
> Leave the signing seed on its offline media. The workflow needs only public reads from the registry.

**Verification and limits**

- The mirror preserves exact served bytes.
- Verification covers the signed fields in `meta.json` and `keys.json`.
- Verification covers the full snapshot digest.
- The checker also fetches the registry health status.
- Extra fields in the metadata and key list are unsigned and may contain text from the registry host.
- The checker limits each metadata and key-list file to 64 KiB.

## Respond to an alert

Open the **Verify and record** step of the failed run.

| Check result | Exit code | What the job records |
| --- | --- | --- |
| Warning | 3 | Records verified files before failing. Fails on each 30-minute run until the warning clears. |
| Rejected check | 1 | Leaves the last verified commit in place. |

- GitHub disables scheduled workflows in public repositories after 60 days without repository activity.
- **Runs stop appearing.** Check the workflow's status in Actions.
- A stopped workflow cannot report its own inactivity.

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

**Run a check by hand**

1. Build `registry-tools` from the pinned source.
2. Put `registry-tools` on `PATH`.
3. Use curl 8.4 or newer and `jq`.
4. Run the checker from the mirror root to verify against `v1/`:

   ```console
   $ sh ../knacksack/scripts/registry/mirror-check.sh https://registry.example.org pinned-roots.txt v1
   ```

- The checker updates files in `v1/` on success or warning.
- **Check without changing the checkout.** Pass a scratch directory containing a copy of `v1/` instead.
