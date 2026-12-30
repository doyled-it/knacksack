<!-- diataxis: how-to -->

# Stage and prove the registry

Use the [deployment runbook](registry-deploy.md#first-deployment) and the [staging proof](registry-deploy.md#staging-proof) to complete this checklist.

> [!WARNING]
> Use separate production credentials and media.

- Use a checkout with the proof tooling and the PR 144 search fix.
- Choose absolute `mirror_checkout` and `sample_checkout` paths outside that checkout.
- Run build and deploy commands from `"$registry_checkout"`.

At the root of the registry checkout, record its path:

```console
$ registry_checkout=$PWD
```

## Prepare accounts

1. **Owner.** Select the Cloudflare account in Workers & Pages and record its ID.

2. **Owner.** Enable multifactor authentication.

3. **Owner.** Subscribe to Workers Paid.

4. **Owner.** Enable R2.

5. **Owner.** Add billing alerts at USD 10 and USD 25.

6. **Owner.** Select the zone and contact domain for `CONTACT_DOMAIN`.

7. **Owner.** Verify forwarding for `abuse@` at that domain in Email Routing.

8. **Owner.** Verify forwarding for `security@` at that domain in Email Routing.

9. **Owner.** Create separate staging and production GitHub OAuth apps with device flow enabled.

10. **Owner.** Record each app's client ID from its settings.

11. **Owner.** Generate a client secret in each app's settings.

12. **Owner.** Create one GitHub API token per environment with no added permissions.

## Prepare the mirror and sample repositories

1. **Owner.** Create the mirror repository outside the Cloudflare account.

2. **Owner.** Clone the mirror repository:

   ```console
   $ git clone https://github.com/doyled-it/knacksack-registry-mirror.git "$mirror_checkout"
   ```

3. **Worker.** Copy the mirror template:

   ```console
   $ cp -R "$registry_checkout/docs/registry-mirror/." "$mirror_checkout/"
   ```

4. **Worker.** Set `KNACKSACK_REF` in the workflow. See [mirror setup](registry-mirror.md#configure-the-mirror).

5. **Owner.** Set the mirror Actions variable `REGISTRY_URL`.

6. **Owner.** In Rulesets, protect mirror `main` from force pushes and deletion while allowing normal fast-forward updates by the workflow.

7. **Owner.** Enable email notifications for failed mirror actions.

8. **Owner.** Create the public `doyled-it/knacksack-registry-sample` repository.

9. **Owner.** Clone the sample repository:

   ```console
   $ git clone https://github.com/doyled-it/knacksack-registry-sample.git "$sample_checkout"
   ```

10. **Worker.** Copy the [sample template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample):

    ```console
    $ cp -R "$registry_checkout/docs/registry-sample/." "$sample_checkout/"
    ```

11. **Owner.** Set the sample Actions variable `REGISTRY_URL`.

12. **Owner.** Set the sample Actions variable `REGISTRY_AUDIENCE`.

## Build the tools and prepare signing keys

1. **Lead.** Record the operating limits, response targets, and offline backup holders.

2. **Owner.** Build the registry tools on the deployment workstation:

   ```console
   $ cargo build -p registry-tools --locked
   ```

3. **Owner.** **Separate signing workstation.** Build the tools there too:

   ```console
   $ cargo build -p registry-tools --locked
   ```

4. **Owner.** On each workstation, set the tools path from the knacksack checkout:

   ```console
   $ export KS_REGISTRY_TOOLS="$PWD/target/debug/registry-tools"
   ```

5. **Owner.** Build `ks` on the deployment workstation:

   ```console
   $ cargo build --bin ks --locked
   ```

6. **Owner.** Export the path to `ks` so you can run it from the sample checkout:

   ```console
   $ export KS_KS="$PWD/target/debug/ks"
   ```

7. **Owner.** Sign in to Wrangler:

   ```console
   $ wrangler login
   ```

8. **Owner.** Bootstrap staging and **supply its OAuth secret and GitHub API token at the prompts**:

   ```console
   $ scripts/registry/bootstrap.sh staging --yes
   ```

9. **Owner.** **Choose private offline signing media for staging and separate media for production.**

10. **Owner.** Point the ceremony at the staging media:

    ```console
    $ export KS_REGISTRY_KEYS_DIR="$staging_media"
    ```

11. **Owner.** Initialize the staging keys:

    ```console
    $ scripts/registry/ceremony.sh init staging
    ```

12. **Owner.** Initialize the production keys before production bootstrap:

    ```console
    $ KS_REGISTRY_KEYS_DIR="$production_media" scripts/registry/ceremony.sh init production
    ```

13. **Owner.** **Distribute operator seeds.**

14. **Owner.** **Store root backups separately.** See [key custody](registry-keys.md#initialize-an-environment).

15. **Owner.** Run the **staging online-seed upload command** printed by the ceremony.

## Configure staging and publish keys

1. **Worker.** Set the staging contact domain.

2. **Worker.** Set the staging OAuth client ID.

3. **Worker.** Set the staging online key ID.

4. **Worker.** Set the staging public overlay.

5. **Worker.** Commit the staging configuration. See [configuration fields](registry-deploy.md#first-deployment).

6. **Owner.** From the deployment checkout, **push the approved deploy commit containing PR 144**:

   ```console
   $ git push -u origin HEAD
   ```

7. **Owner.** Export the staging public roots:

   ```console
   $ export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"
   ```

8. **Owner.** Set the sample Actions variable `REGISTRY_ROOT_KEYS` to the staging public pins.

9. **Owner.** In the mirror checkout, write the staging public pins to `pinned-roots.txt`.

10. **Owner.** Write one `key_id:base64` per line. See [pin format](registry-mirror.md#configure-the-mirror).

11. **Owner.** Stage the mirror configuration:

    ```console
    $ git -C "$mirror_checkout" add .github/workflows/mirror.yml pinned-roots.txt README.md
    ```

12. **Owner.** Commit the mirror configuration:

    ```console
    $ git -C "$mirror_checkout" commit -m "ci: configure the staging registry mirror"
    ```

13. **Owner.** Push the mirror configuration to the default branch:

    ```console
    $ git -C "$mirror_checkout" push -u origin HEAD:main
    ```

14. **Owner.** **Before accepting the unreachable-list warning, confirm the serial against deployment records.**

15. **Owner.** Publish the staging key list with the exported `KS_REGISTRY_TOOLS`.

    - **First list with an unreachable staging endpoint.** Append `--live-list-unreachable` to the command.

    Run the publish command:

    ```console
    $ scripts/registry/publish-keys.sh staging "$KS_REGISTRY_KEYS_DIR/staging/keys.json" --yes
    ```

## Deploy and verify staging

1. **Lead.** Dry-run the staging deployment:

   ```console
   $ scripts/registry/deploy.sh staging
   ```

2. **Owner.** **Deploy staging for the first time**:

   ```console
   $ scripts/registry/deploy.sh staging --yes --first
   ```

3. **Owner.** Attach the staging domain under **Workers & Pages > Settings > Domains & Routes**.

4. **Owner.** Add the staging WAF rate limit.

5. **Owner.** Test the staging WAF rate limit. See [cost controls](registry-deploy.md#cost-controls-and-publishing-pause).

6. **Lead.** Run this in the deployed checkout and record the result as `deployed_staging_sha`:

   ```console
   $ git rev-parse HEAD
   ```

7. **Lead.** Verify the staging index signature.

8. **Lead.** Verify that health returns HTTP 200.

9. **Lead.** **Health reports missing daily maintenance.** Wait for the 04:00 UTC run.

10. **Owner.** In mirror **Actions > Mirror registry**, click **Run workflow** on `main`.

11. **Owner.** Check the verification report.

12. **Owner.** Check the first index commit.

## Prepare the sample versions

1. **Owner.** In the sample checkout, set `KNACKSACK_REF` in `.github/workflows/publish.yml` to `deployed_staging_sha`.

2. **Owner.** Stage the files in the sample checkout:

   ```console
   $ git add -A
   ```

3. **Owner.** Stay in the sample checkout for the following commit and tag commands.

4. **Owner.** Commit the sample files:

   ```console
   $ git commit -m "feat: add staging registry sample"
   ```

5. **Owner.** Push to initialize the sample default branch:

   ```console
   $ git push -u origin HEAD:main
   ```

6. **Owner.** Tag the first sample version:

   ```console
   $ git tag v0.1.0
   ```

7. **Owner.** Push the tag before the runner's `oidc` step:

   ```console
   $ git push origin tag v0.1.0
   ```

8. **Owner.** Set the version to 0.1.1 in the sample checkout:

   ```console
   $ "$KS_KS" version 0.1.1
   ```

9. **Owner.** Stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files:

   ```console
   $ git add -A
   ```

10. **Owner.** Commit the 0.1.1 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.1.1"
    ```

11. **Owner.** Tag version 0.1.1:

    ```console
    $ git tag v0.1.1
    ```

12. **Owner.** Set the version to 0.1.2 in the sample checkout:

    ```console
    $ "$KS_KS" version 0.1.2
    ```

13. **Owner.** Stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files:

    ```console
    $ git add -A
    ```

14. **Owner.** Commit the 0.1.2 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.1.2"
    ```

15. **Owner.** Tag version 0.1.2:

    ```console
    $ git tag v0.1.2
    ```

16. **Owner.** Set the version to 0.2.0 in the sample checkout:

    ```console
    $ "$KS_KS" version 0.2.0
    ```

17. **Owner.** Stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files:

    ```console
    $ git add -A
    ```

18. **Owner.** Commit the 0.2.0 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.2.0"
    ```

19. **Owner.** Tag version 0.2.0:

    ```console
    $ git tag release/0.2.0
    ```

20. **Owner.** Push the commits to the sample default branch:

    ```console
    $ git push origin HEAD:main
    ```

## Run the staging proof

1. **Worker.** Return to `"$registry_checkout"`.

2. **Worker.** Run the staging proof in `--dry-run` mode. See [the command and environment variables](registry-deploy.md#staging-proof).

3. **Owner.** **Start the live runner.**

4. **Owner.** Open a second terminal in the sample checkout for tag pushes.

5. **Owner.** Push the tag at the `device` prompt:

   ```console
   $ git push origin tag v0.1.1
   ```

6. **Owner.** **Complete the device-flow authorization.**

7. **Owner.** At the `takedown` prompt, **push the tag only after both custodians authorize the takedown**:

   ```console
   $ git push origin tag v0.1.2
   ```

8. **Owner.** Push the tag at the `slash-tag` prompt:

   ```console
   $ git push origin tag release/0.2.0
   ```

## Record the evidence

1. **Owner.** Perform the [frozen-writer drill](registry-deploy.md#frozen-writer-drill).

2. **Lead.** Attach gate G evidence.

3. **Lead.** Attach gate S screenshots.

4. **Lead.** Verify mirror alerts.

5. **Lead.** Record the proven staging commit.
