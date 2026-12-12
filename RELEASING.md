# Release knacksack

<!-- diataxis: how-to -->

Use the Release workflow to build the six native archives, publish them on
GitHub, publish both crates on crates.io, and update the Homebrew tap.

## One-time setup

- [ ] Create the public `doyled-it/homebrew-knacksack` repository with an
  initial commit on its default branch. The workflow writes `Formula/knacksack.rb`.
- [ ] Create the `github-release`, `crates-io`, and `homebrew` environments in
  knacksack's repository settings. Require a reviewer in each environment and allow
  deployment from tags matching `v*`. [GitHub environment settings](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments)
- [ ] Create a crates.io API token with permission to publish `knacksack-index`
  and `knacksack`. Grant permission to publish a new crate for each crate's first
  release.
  Save the token as `CARGO_REGISTRY_TOKEN` in the `crates-io` environment.
  [Cargo publishing guide](https://doc.rust-lang.org/cargo/reference/publishing.html)
- [ ] Create a fine-grained GitHub personal access token restricted to
  `doyled-it/homebrew-knacksack` with Contents read and write access.
  Save it as `HOMEBREW_TAP_TOKEN` in the `homebrew` environment.
  [GitHub personal access token settings](https://github.com/settings/personal-access-tokens/new)

## Rehearse the release

1. In the root `Cargo.toml`, set the workspace version and the
   `knacksack-index` workspace dependency version to the release version.
   Merge those changes and the corresponding `Cargo.lock` update into `main`.
   Wait for the CI run for that commit.
2. Open Actions, select Release, and run the workflow manually on `main`.
   The manual run builds and packages the same assets as a tag run. It
   uploads them as the `release-assets` run artifact and skips attestation
   and publication.
3. Download and extract `release-assets`. Check for four `.tar.gz` files, two
   `.zip` files, `SHA256SUMS`, `install.sh`, and `install.ps1`. From the
   extracted directory, run `sha256sum --check SHA256SUMS` on Linux or
   `shasum -a 256 -c SHA256SUMS` on macOS. Each archive contains both
   executables, `LICENSE`, `README.md`, and `THIRD-PARTY-NOTICES.md`.
4. From a clean checkout of the same commit, rehearse publishing both crates
   with stable Cargo. The CI `crate-package` job builds the CLI from the two
   extracted archives. The dry run skips Cargo's internal verification because
   its temporary registry can fail to verify an unpublished dependency.
   [Cargo issue #14396](https://github.com/rust-lang/cargo/issues/14396)

   ```sh
   cargo package --locked -p knacksack-index
   cargo package -p knacksack-index -p knacksack --locked --no-verify
   cargo publish --workspace --dry-run --locked --no-verify
   ```

## Publish

1. Fetch `main` and select the exact commit that passed the rehearsal and
   its push CI run. Set `tag` to the Cargo version with a leading `v`.
   Only stable tags of the form `vMAJOR.MINOR.PATCH` trigger publication.
   For a prerelease, run the manual rehearsal to build and package the assets.
   The release check requires the tag to match the Cargo version, its commit
   to be an ancestor of `main`, and a successful push CI run for that commit.

   ```sh
   git fetch origin main
   commit=$(git rev-parse origin/main)
   tag=v0.1.0
   gh run list --workflow ci.yml --branch main --event push --commit "$commit" --limit 1
   ```

2. With maintainer approval to publish, create and push the tag.

   ```sh
   git tag -a "$tag" "$commit" -m "Release $tag"
   git push origin "refs/tags/$tag"
   ```

3. Wait for the Release workflow to attest the assets, then approve the
   `github-release` deployment. Check the uploaded assets on the GitHub Release
   and verify a downloaded archive with
   `gh attestation verify <archive> --repo doyled-it/knacksack`.
4. Approve the `crates-io` deployment after checking the GitHub Release.
   Cargo publishes `knacksack-index` first and waits for it to appear in the
   registry before publishing `knacksack`. Once both crates are published,
   approve `homebrew` and check the formula commit in the tap.
5. On a supported system, verify the published install with
   `cargo install knacksack --locked` or
   `brew install doyled-it/knacksack/knacksack`, then run `ks --version`.
