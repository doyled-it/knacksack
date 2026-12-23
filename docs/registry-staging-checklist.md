<!-- diataxis: how-to -->

# Stage and prove the registry

Use the [deployment runbook](registry-deploy.md#first-deployment) for values
and procedures. Run the steps in order. Use staging first and keep production
credentials and key material separate.

1. **Owner:** Select the Cloudflare account in Workers & Pages and record its ID.
2. **Owner:** Enable multifactor authentication and subscribe to Workers Paid.
3. **Owner:** Enable R2.
4. **Owner:** Add billing alerts at USD 10 and USD 25.
5. **Owner:** Select the zone and contact domain for `CONTACT_DOMAIN`.
6. **Owner:** In Email Routing, verify forwarding for `abuse@` and `security@` at that domain.
7. **Owner:** Create the staging OAuth app with device flow enabled.
8. **Owner:** Create a separate production OAuth app with device flow enabled.
9. **Owner:** Create one GitHub API token per environment with no added permissions for public repository reads.
10. **Owner:** Create the mirror repository outside the Cloudflare account.
11. **Worker:** Copy the mirror template and set its workflow's `KNACKSACK_REF` to the verifier commit. [Mirror setup](registry-mirror.md#configure-the-mirror)
12. **Owner:** Set the mirror Actions variable `REGISTRY_URL`.
13. **Owner:** Create the public `doyled-it/knacksack-registry-sample` repository.
14. **Worker:** Copy the sample template and set its workflow's `KNACKSACK_REF` to the staging commit. [Sample template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample)
15. **Owner:** Set sample Actions variables `REGISTRY_URL` and `REGISTRY_AUDIENCE`.
16. **Lead:** Record the operating limits, response targets and offline backup holders.
17. **Worker:** Run `cargo build -p registry-tools --locked`.
18. **Owner:** Run `wrangler login` on the deployment workstation.
19. **Owner:** Run `scripts/registry/bootstrap.sh staging --yes`.
20. **Owner:** Run `scripts/registry/ceremony.sh init staging` on staging media.
21. **Owner:** Run `scripts/registry/ceremony.sh init production` on separate production media before production bootstrap.
22. **Owner:** Distribute operator seeds to their designated custodians and store root backups separately. [Key custody](registry-keys.md#initialize-an-environment)
23. **Owner:** Run the staging online-seed upload command printed by the ceremony.
24. **Worker:** Set the contact domain, public key IDs and overlay, then commit the staging configuration. [Configuration fields](registry-deploy.md#first-deployment)
25. **Owner:** Set sample Actions variable `REGISTRY_ROOT_KEYS` and add the corresponding staging pins to the mirror.
26. **Owner:** Run `scripts/registry/publish-keys.sh staging "$KS_REGISTRY_KEYS_DIR/staging/keys.json" --yes` using the first-list option when required.
27. **Lead:** Run `scripts/registry/deploy.sh staging` to review the planned deployment.
28. **Owner:** Run `scripts/registry/deploy.sh staging --yes --first`.
29. **Owner:** Attach the staging domain under **Workers & Pages > Settings > Domains & Routes**.
30. **Owner:** Add and test the staging WAF rate limit. [Cost controls](registry-deploy.md#cost-controls-and-publishing-pause)
31. **Lead:** Check staging health, `/status`, and `/.well-known/security.txt`.
32. **Owner:** From the sample checkout, push the tagged commits and run `git push origin tag v0.1.0` for the OIDC run.
33. **Worker:** Run the staging proof in `--dry-run` mode. [Proof commands](registry-deploy.md#staging-proof)
34. **Owner:** Run the live staging proof, completing the device prompts and the operator takedown with both custodians.
35. **Owner:** Drill the frozen-writer procedure on staging. [Recovery procedure](registry-deploy.md#frozen-writer)
36. **Lead:** Attach the transcript and recovery evidence for gate G and the screenshots for gate S.
37. **Lead:** Verify an accepted mirror run and working alerts, then record the proven staging commit.
