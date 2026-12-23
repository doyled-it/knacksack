# Staging registry sample

Copy this directory, including its hidden workflow directory, to the root of
the public `doyled-it/knacksack-registry-sample` repository. The workflow runs
in the sample repository. Knacksack's CI checks the template as a fixture.

Set the workflow's `KNACKSACK_REF` to the full commit deployed on staging.
Under **Settings > Secrets and variables > Actions > Variables**, set
`REGISTRY_URL` to the staging origin (for example, `https://registry.example.org`),
`REGISTRY_ROOT_KEYS` to its whitespace-separated public `id:base64` pins,
and `REGISTRY_AUDIENCE` to the staging OIDC audience.

Push the initial commit to the default branch, then push its `v0.1.0` tag to
start the OIDC workflow. For each subsequent proof tag, update
`[package].version` and push that commit to the default branch before pushing
its tag. Prepare `v0.1.1` and `v0.1.2` for the device-flow checks and
`release/0.2.0` for the slash-tag check. Those tags leave publication to the
proof runner.
