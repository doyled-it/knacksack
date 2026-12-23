<!-- diataxis: how-to -->

# Stage and prove the registry

Use the [deployment runbook](registry-deploy.md#first-deployment) and
[staging proof commands](registry-deploy.md#staging-proof) for values and
procedures. Use separate production credentials and media.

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
12. **Worker:** Copy the mirror template and set its workflow's `KNACKSACK_REF`. [Mirror setup](registry-mirror.md#configure-the-mirror)
13. **Owner:** Set the mirror Actions variable `REGISTRY_URL`.
14. **Owner:** In Rulesets, protect mirror `main` from force pushes and deletion.
15. **Owner:** Enable email notifications for failed mirror actions.
16. **Owner:** Create the public `doyled-it/knacksack-registry-sample` repository.
17. **Worker:** Copy the sample template including its hidden workflow directory. [Sample template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample)
18. **Owner:** Set sample Actions variables `REGISTRY_URL` and `REGISTRY_AUDIENCE`.
19. **Lead:** Record the operating limits, response targets, and offline backup holders.
20. **Owner:** Run `cargo build -p registry-tools --locked` on the deployment workstation.
21. **Owner:** Run `wrangler login`.
22. **Owner:** Run `scripts/registry/bootstrap.sh staging --yes` and supply the staging OAuth secret and GitHub API token at the prompts.
23. **Owner:** Select private offline signing media for staging and separate media for production.
24. **Owner:** Run `export KS_REGISTRY_KEYS_DIR="$staging_media"`.
25. **Owner:** Run `scripts/registry/ceremony.sh init staging`.
26. **Owner:** Run `KS_REGISTRY_KEYS_DIR="$production_media" scripts/registry/ceremony.sh init production` before production bootstrap.
27. **Owner:** Distribute operator seeds and store root backups separately. [Key custody](registry-keys.md#initialize-an-environment)
28. **Owner:** Run the staging online-seed upload command printed by the ceremony.
29. **Worker:** Set the staging contact domain, OAuth client ID, online key ID and public overlay, then commit the configuration. [Configuration fields](registry-deploy.md#first-deployment)
30. **Owner:** From the deployment checkout, run `git push -u origin HEAD` for the approved deploy commit containing PR 144.
31. **Owner:** Run `export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"`.
32. **Owner:** Set sample Actions variable `REGISTRY_ROOT_KEYS` and add the staging pins to the mirror.
33. **Owner:** Run `scripts/registry/publish-keys.sh staging "$KS_REGISTRY_KEYS_DIR/staging/keys.json" --yes` with the first-list option when required.
34. **Lead:** Run `scripts/registry/deploy.sh staging`.
35. **Owner:** Run `scripts/registry/deploy.sh staging --yes --first`.
36. **Owner:** Attach the staging domain under **Workers & Pages > Settings > Domains & Routes**.
37. **Owner:** Add and test the staging WAF rate limit. [Cost controls](registry-deploy.md#cost-controls-and-publishing-pause)
38. **Lead:** Record `git rev-parse HEAD` from the deployed checkout as `deployed_staging_sha`.
39. **Lead:** Verify that the staging index is signed and health is HTTP 200. Wait for the 04:00 UTC run if health reports missing daily maintenance.
40. **Owner:** In mirror **Actions > Mirror**, click **Run workflow** and check the first run.
41. **Owner:** In the sample checkout, set `KNACKSACK_REF` in `.github/workflows/publish.yml` to `deployed_staging_sha`.
42. **Owner:** Run `git add .` in the sample checkout.
43. **Owner:** Run `git commit -m "feat: add staging registry sample"`.
44. **Owner:** Run `git push origin HEAD` to the sample default branch.
45. **Owner:** Run `git tag v0.1.0`.
46. **Owner:** Run `git push origin tag v0.1.0` before the runner's `oidc` step.
47. **Owner:** Run `ks version 0.1.1` in the sample checkout.
48. **Owner:** Run `git commit -am "chore: prepare sample 0.1.1"`.
49. **Owner:** Run `git tag v0.1.1`.
50. **Owner:** Run `ks version 0.1.2`.
51. **Owner:** Run `git commit -am "chore: prepare sample 0.1.2"`.
52. **Owner:** Run `git tag v0.1.2`.
53. **Owner:** Run `ks version 0.2.0`.
54. **Owner:** Run `git commit -am "chore: prepare sample 0.2.0"`.
55. **Owner:** Run `git tag release/0.2.0`.
56. **Owner:** Run `git push origin HEAD` to put those commits on the default branch.
57. **Worker:** Run the staging proof in `--dry-run` mode.
58. **Owner:** Start the live runner. Use a second terminal in the sample checkout for tag pushes.
59. **Owner:** Run `git push origin tag v0.1.1` at the `device` prompt, then complete the device-flow authorization.
60. **Owner:** Run `git push origin tag v0.1.2` at the `takedown` prompt after both custodians authorize the takedown.
61. **Owner:** Run `git push origin tag release/0.2.0` at the `slash-tag` prompt.
62. **Owner:** Perform the [frozen-writer drill](registry-deploy.md#frozen-writer-drill).
63. **Lead:** Attach gate G evidence and gate S screenshots, verify mirror alerts, and record the proven staging commit.
