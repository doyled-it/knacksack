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

13. **Owner.** Create the mirror repository outside the Cloudflare account.

14. **Owner.** Clone the mirror repository:

    ```console
    $ git clone https://github.com/doyled-it/knacksack-registry-mirror.git "$mirror_checkout"
    ```

15. **Worker.** Copy the mirror template:

    ```console
    $ cp -R "$registry_checkout/docs/registry-mirror/." "$mirror_checkout/"
    ```

16. **Worker.** Set `KNACKSACK_REF` in the workflow. See [mirror setup](registry-mirror.md#configure-the-mirror).

17. **Owner.** Set the mirror Actions variable `REGISTRY_URL`.

18. **Owner.** In Rulesets, protect mirror `main` from force pushes and deletion while allowing normal fast-forward updates by the workflow.

19. **Owner.** Enable email notifications for failed mirror actions.

20. **Owner.** Create the public `doyled-it/knacksack-registry-sample` repository.

21. **Owner.** Clone the sample repository:

    ```console
    $ git clone https://github.com/doyled-it/knacksack-registry-sample.git "$sample_checkout"
    ```

22. **Worker.** Copy the [sample template](https://github.com/doyled-it/knacksack/tree/main/docs/registry-sample):

    ```console
    $ cp -R "$registry_checkout/docs/registry-sample/." "$sample_checkout/"
    ```

23. **Owner.** Set the sample Actions variable `REGISTRY_URL`.

24. **Owner.** Set the sample Actions variable `REGISTRY_AUDIENCE`.

25. **Lead.** Record the operating limits, response targets, and offline backup holders.

26. **Owner.** Build the registry tools on the deployment workstation:

    ```console
    $ cargo build -p registry-tools --locked
    ```

27. **Owner.** **Separate signing workstation.** Build the tools there too:

    ```console
    $ cargo build -p registry-tools --locked
    ```

28. **Owner.** On each workstation, set the tools path from the knacksack checkout:

    ```console
    $ export KS_REGISTRY_TOOLS="$PWD/target/debug/registry-tools"
    ```

29. **Owner.** Build `ks` on the deployment workstation:

    ```console
    $ cargo build --bin ks --locked
    ```

30. **Owner.** Export the path to `ks` so you can run it from the sample checkout:

    ```console
    $ export KS_KS="$PWD/target/debug/ks"
    ```

31. **Owner.** Sign in to Wrangler:

    ```console
    $ wrangler login
    ```

32. **Owner.** Bootstrap staging and **supply its OAuth secret and GitHub API token at the prompts**:

    ```console
    $ scripts/registry/bootstrap.sh staging --yes
    ```

33. **Owner.** **Choose private offline signing media for staging and separate media for production.**

34. **Owner.** Point the ceremony at the staging media:

    ```console
    $ export KS_REGISTRY_KEYS_DIR="$staging_media"
    ```

35. **Owner.** Initialize the staging keys:

    ```console
    $ scripts/registry/ceremony.sh init staging
    ```

36. **Owner.** Initialize the production keys before production bootstrap:

    ```console
    $ KS_REGISTRY_KEYS_DIR="$production_media" scripts/registry/ceremony.sh init production
    ```

37. **Owner.** **Distribute operator seeds.**

38. **Owner.** **Store root backups separately.** See [key custody](registry-keys.md#initialize-an-environment).

39. **Owner.** Run the **staging online-seed upload command** printed by the ceremony.

40. **Worker.** Set the staging contact domain.

41. **Worker.** Set the staging OAuth client ID.

42. **Worker.** Set the staging online key ID.

43. **Worker.** Set the staging public overlay.

44. **Worker.** Commit the staging configuration. See [configuration fields](registry-deploy.md#first-deployment).

45. **Owner.** From the deployment checkout, **push the approved deploy commit containing PR 144**:

    ```console
    $ git push -u origin HEAD
    ```

46. **Owner.** Export the staging public roots:

    ```console
    $ export KS_REGISTRY_ROOT_KEYS="$staging_public_roots"
    ```

47. **Owner.** Set the sample Actions variable `REGISTRY_ROOT_KEYS` to the staging public pins.

48. **Owner.** In the mirror checkout, write the staging public pins to `pinned-roots.txt`.

49. **Owner.** Write one `key_id:base64` per line. See [pin format](registry-mirror.md#configure-the-mirror).

50. **Owner.** Stage the mirror configuration:

    ```console
    $ git -C "$mirror_checkout" add .github/workflows/mirror.yml pinned-roots.txt README.md
    ```

51. **Owner.** Commit the mirror configuration:

    ```console
    $ git -C "$mirror_checkout" commit -m "ci: configure the staging registry mirror"
    ```

52. **Owner.** Push the mirror configuration to the default branch:

    ```console
    $ git -C "$mirror_checkout" push -u origin HEAD:main
    ```

53. **Owner.** **Confirm the serial against deployment records.**

54. **Owner.** Publish the staging key list with the exported `KS_REGISTRY_TOOLS`.

    - **First list with an unreachable staging endpoint.** Append `--live-list-unreachable` to the command.

    Run the publish command:

    ```console
    $ scripts/registry/publish-keys.sh staging "$KS_REGISTRY_KEYS_DIR/staging/keys.json" --yes
    ```

55. **Lead.** Dry-run the staging deployment:

    ```console
    $ scripts/registry/deploy.sh staging
    ```

56. **Owner.** **Deploy staging for the first time**:

    ```console
    $ scripts/registry/deploy.sh staging --yes --first
    ```

57. **Owner.** Attach the staging domain under **Workers & Pages > Settings > Domains & Routes**.

58. **Owner.** Add the staging WAF rate limit.

59. **Owner.** Test the staging WAF rate limit. See [cost controls](registry-deploy.md#cost-controls-and-publishing-pause).

60. **Lead.** Run this in the deployed checkout and record the result as `deployed_staging_sha`:

    ```console
    $ git rev-parse HEAD
    ```

61. **Lead.** Verify the staging index signature.

62. **Lead.** Verify that health returns HTTP 200.

63. **Lead.** **Health reports missing daily maintenance.** Wait for the 04:00 UTC run.

64. **Owner.** In mirror **Actions > Mirror registry**, click **Run workflow** on `main`.

65. **Owner.** Check the verification report.

66. **Owner.** Check the first index commit.

67. **Owner.** In the sample checkout, set `KNACKSACK_REF` in `.github/workflows/publish.yml` to `deployed_staging_sha`.

68. **Owner.** Stage the files in the sample checkout:

    ```console
    $ git add -A
    ```

69. **Owner.** Stay in the sample checkout for the following commit and tag commands.

70. **Owner.** Commit the sample files:

    ```console
    $ git commit -m "feat: add staging registry sample"
    ```

71. **Owner.** Push to initialize the sample default branch:

    ```console
    $ git push -u origin HEAD:main
    ```

72. **Owner.** Tag the first sample version:

    ```console
    $ git tag v0.1.0
    ```

73. **Owner.** Push the tag before the runner's `oidc` step:

    ```console
    $ git push origin tag v0.1.0
    ```

74. **Owner.** Set the version to 0.1.1 in the sample checkout:

    ```console
    $ "$KS_KS" version 0.1.1
    ```

75. **Owner.** Stage the version change and any generated `.claude-plugin/` and `.codex-plugin/` files:

    ```console
    $ git add -A
    ```

76. **Owner.** Commit the 0.1.1 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.1.1"
    ```

77. **Owner.** Tag version 0.1.1:

    ```console
    $ git tag v0.1.1
    ```

78. **Owner.** Set the version to 0.1.2 in the sample checkout:

    ```console
    $ "$KS_KS" version 0.1.2
    ```

79. **Owner.** Stage the 0.1.2 version change:

    ```console
    $ git add -A
    ```

80. **Owner.** Commit the 0.1.2 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.1.2"
    ```

81. **Owner.** Tag version 0.1.2:

    ```console
    $ git tag v0.1.2
    ```

82. **Owner.** Set the version to 0.2.0 in the sample checkout:

    ```console
    $ "$KS_KS" version 0.2.0
    ```

83. **Owner.** Stage the 0.2.0 version change:

    ```console
    $ git add -A
    ```

84. **Owner.** Commit the 0.2.0 version change:

    ```console
    $ git commit -m "chore: prepare sample 0.2.0"
    ```

85. **Owner.** Tag version 0.2.0:

    ```console
    $ git tag release/0.2.0
    ```

86. **Owner.** Push the commits to the sample default branch:

    ```console
    $ git push origin HEAD:main
    ```

87. **Worker.** Return to `"$registry_checkout"`.

88. **Worker.** Run the staging proof in `--dry-run` mode. See [the command and environment variables](registry-deploy.md#staging-proof).

89. **Owner.** **Start the live runner.**

90. **Owner.** Open a second terminal in the sample checkout for tag pushes.

91. **Owner.** Push the tag at the `device` prompt:

    ```console
    $ git push origin tag v0.1.1
    ```

92. **Owner.** **Complete the device-flow authorization.**

93. **Owner.** At the `takedown` prompt, **push the tag only after both custodians authorize the takedown**:

    ```console
    $ git push origin tag v0.1.2
    ```

94. **Owner.** Push the tag at the `slash-tag` prompt:

    ```console
    $ git push origin tag release/0.2.0
    ```

95. **Owner.** Perform the [frozen-writer drill](registry-deploy.md#frozen-writer-drill).

96. **Lead.** Attach gate G evidence.

97. **Lead.** Attach gate S screenshots.

98. **Lead.** Verify mirror alerts.

99. **Lead.** Record the proven staging commit.
