<!-- diataxis: how-to -->

# Stage and prove the registry

Use the [deployment runbook](registry-deploy.md#first-deployment) and
[staging proof commands](registry-deploy.md#staging-proof) for values and
procedures. Use separate production credentials and media.

Start in a knacksack checkout that contains the proof tooling and the PR 144
search fix. Run `registry_checkout=$PWD` from its root. Choose absolute paths for `mirror_checkout` and `sample_checkout` outside that checkout.
Run build and deployment commands from `"$registry_checkout"`.

1. **Owner:** Select the Cloudflare account in Workers & Pages and record its ID.
2. **Owner:** Enable multifactor authentication and subscribe to Workers Paid.
3. **Owner:** Enable R2.
4. **Owner:** Add billing alerts at USD 10 and USD 25.
5. **Owner:** Select the zone and contact domain for `CONTACT_DOMAIN`.
6. **Owner:** In Email Routing, verify forwarding for `abuse@` and `security@` at that domain.
7. **Owner:** Create separate staging and production GitHub OAuth apps with device flow enabled.
8. **Owner:** Record each app's client ID from its settings.
9. **Owner:** Generate a client secret in each app's settings.
10. **Owner:** Create one GitHub API token per environment with no added permissions.
11. **Owner:** Create the mirror repository outside the Cloudflare account.
12. **Owner:** Run `git clone https://github.com/doyled-it/knacksack-registry-mirror.git "$mirror_checkout"`.
13. **Worker:** Copy the mirror template with `cp -R "$registry_checkout/docs/registry-mirror/." "$mirror_checkout/"` and set its workflow's `KNACKSACK_REF`. [Mirror setup](registry-mirror.md#configure-the-mirror)
14. **Owner:** Set the mirror Actions variable `REGISTRY_URL`.
15. **Owner:** In Rulesets, protect mirror `main` from force pushes and deletion while allowing normal fast-forward updates by the workflow.
16. **Owner:** Enable email notifications for failed mirror actions.
17. **Owner:** Create the public `doyled-it/knacksack-registry-sample` repository.
18. **Owner:** Run `git clone https://github.com/doyled-it/knacksack-registry-sample.git "$sample_checkout"`.
19. **Worker:** Copy the sample template with `cp -R "$registry_checkout/docs/registry-sample/." "$sample_checkout/"`. [Sample template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample)
20. **Owner:** Set sample Actions variables `REGISTRY_URL` and `REGISTRY_AUDIENCE`.
21. **Lead:** Record the operating limits, response targets, and offline backup holders.
22. **Owner:** Run `cargo build -p registry-tools --locked` on the deployment workstation. Build the tools on the offline signing workstation as well if you use a separate machine.
23. **Owner:** Run `export KS_REGISTRY_TOOLS="$PWD/target/debug/registry-tools"` from the knacksack checkout on each workstation.
24. **Owner:** Run `cargo build --bin ks --locked` on the deployment workstation.
25. **Owner:** Run `export KS_KS="$PWD/target/debug/ks"` so the executable is available from the sample checkout.
26. **Owner:** Run `wrangler login`.
27. **Owner:** Run `scripts/registry/bootstrap.sh staging --yes` and supply the staging OAuth secret and GitHub API token at the prompts.
28. **Owner:** Select private offline signing media for staging and separate media for production.
29. **Owner:** Run `export KS_REGISTRY_KEYS_DIR="$staging_media"`.
30. **Owner:** Run `scripts/registry/ceremony.sh init staging`.
31. **Owner:** Run `KS_REGISTRY_KEYS_DIR="$production_media" scripts/registry/ceremony.sh init production` before production bootstrap.
32. **Owner:** Distribute operator seeds and store root backups separately. [Key custody](registry-keys.md#initialize-an-environment)
33. **Owner:** Run the staging online-seed upload command printed by the ceremony.
34. **Worker:** Set the staging contact domain, OAuth client ID, online key ID and public overlay, then commit the configuration. [Configuration fields](registry-deploy.md#first-deployment)
35. **Owner:** From the deployment checkout, run `git push -u origin HEAD` for the approved deploy commit containing PR 144.
36. **Owner:** Run `export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"`.
37. **Owner:** Set the sample Actions variable `REGISTRY_ROOT_KEYS` to the staging public pins.
38. **Owner:** In the mirror checkout, write the staging public pins to `pinned-roots.txt`, one `key_id:base64` per line. [Pin format](registry-mirror.md#configure-the-mirror)
39. **Owner:** Run `git -C "$mirror_checkout" add .github/workflows/mirror.yml pinned-roots.txt README.md`.
40. **Owner:** Run `git -C "$mirror_checkout" commit -m "ci: configure the staging registry mirror"`.
41. **Owner:** Run `git -C "$mirror_checkout" push -u origin HEAD:main`.
42. **Owner:** Run `scripts/registry/publish-keys.sh staging "$KS_REGISTRY_KEYS_DIR/staging/keys.json" --yes` with the exported `KS_REGISTRY_TOOLS`. For the first list, append `--live-list-unreachable` if the staging endpoint is unreachable. Confirm the serial against deployment records.
43. **Lead:** Run `scripts/registry/deploy.sh staging`.
44. **Owner:** Run `scripts/registry/deploy.sh staging --yes --first`.
45. **Owner:** Attach the staging domain under **Workers & Pages > Settings > Domains & Routes**.
46. **Owner:** Add and test the staging WAF rate limit. [Cost controls](registry-deploy.md#cost-controls-and-publishing-pause)
47. **Lead:** Record `git rev-parse HEAD` from the deployed checkout as `deployed_staging_sha`.
48. **Lead:** Verify that the staging index is signed and health is HTTP 200. Wait for the 04:00 UTC run if health reports missing daily maintenance.
49. **Owner:** In mirror **Actions > Mirror registry**, click **Run workflow** on `main` and check the verification report and first index commit.
50. **Owner:** In the sample checkout, set `KNACKSACK_REF` in `.github/workflows/publish.yml` to `deployed_staging_sha`.
51. **Owner:** In the sample checkout, run `git add -A`. Run the sample commit and tag commands below in that checkout.
52. **Owner:** Run `git commit -m "feat: add staging registry sample"`.
53. **Owner:** Run `git push -u origin HEAD:main` to initialize the sample default branch.
54. **Owner:** Run `git tag v0.1.0`.
55. **Owner:** Run `git push origin tag v0.1.0` before the runner's `oidc` step.
56. **Owner:** Run `"$KS_KS" version 0.1.1` in the sample checkout.
57. **Owner:** Run `git add -A` to stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files.
58. **Owner:** Run `git commit -m "chore: prepare sample 0.1.1"`.
59. **Owner:** Run `git tag v0.1.1`.
60. **Owner:** Run `"$KS_KS" version 0.1.2` in the sample checkout.
61. **Owner:** Run `git add -A` to stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files.
62. **Owner:** Run `git commit -m "chore: prepare sample 0.1.2"`.
63. **Owner:** Run `git tag v0.1.2`.
64. **Owner:** Run `"$KS_KS" version 0.2.0` in the sample checkout.
65. **Owner:** Run `git add -A` to stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files.
66. **Owner:** Run `git commit -m "chore: prepare sample 0.2.0"`.
67. **Owner:** Run `git tag release/0.2.0`.
68. **Owner:** Run `git push origin HEAD:main` to put those commits on the sample default branch.
69. **Worker:** Return to `"$registry_checkout"` and run the staging proof in `--dry-run` mode. [Command and environment variables](registry-deploy.md#staging-proof)
70. **Owner:** Start the live runner. Use a second terminal in the sample checkout for tag pushes.
71. **Owner:** Run `git push origin tag v0.1.1` at the `device` prompt, then complete the device-flow authorization.
72. **Owner:** Run `git push origin tag v0.1.2` at the `takedown` prompt after both custodians authorize the takedown.
73. **Owner:** Run `git push origin tag release/0.2.0` at the `slash-tag` prompt.
74. **Owner:** Perform the [frozen-writer drill](registry-deploy.md#frozen-writer-drill).
75. **Lead:** Attach gate G evidence and gate S screenshots, verify mirror alerts, and record the proven staging commit.
