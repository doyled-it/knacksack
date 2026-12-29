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

Before tagging 0.1.0, complete the [production key ceremony](docs/registry-keys.md)
to create the active root. Set `KS_SPARE_ROOT_DIR` to a private directory outside
Git on separate offline signing media in the spare custodian's control. Generate
and back up a second root using the key rotation procedure. Keep its seed and
verified backup under separate custody from the active root.

```sh
cargo build -p registry-tools --locked
target/debug/registry-tools gen-key --id production-root-2 --out "$KS_SPARE_ROOT_DIR"
sed 's/^ed25519-public://' "$KS_SPARE_ROOT_DIR/production-root-2.pub"
```

Between the markers in `crates/knacksack/src/registry_client/pinned.rs`, paste
the production index URL, the two root key IDs and their untagged base64
public keys, and the production OAuth app client ID as `Some("...")`. Keep the
production OIDC audience set to `knacksack-registry`. Run
`scripts/check-pinned-roots.sh` and commit the pins.

The Release workflow checks the HTTPS production hostname, two distinct
32-byte base64 public keys with unique nonempty IDs, the production audience,
and a nonempty OAuth client ID. It also loads the compiled pins before building
tagged artifacts. To reject staging pins, set the optional
`KS_FORBIDDEN_KEYS` Actions variable to their key IDs and base64 public keys,
separated by spaces. An unset variable leaves the staging list empty.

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

## Host the docs site

The docs site is served by Cloudflare Workers static assets at
`knacksack.doyled-it.com`. `wrangler.jsonc` defines an assets-only Worker named
`knacksack-docs` that serves `target/docs-site`. GitHub Actions only builds and
checks the site; it holds no Cloudflare token and has no deploy job.

The build command, which runs on Linux x86_64 with `python3` and no Rust
toolchain, downloads the pinned and checksum-verified mdBook and builds the site.

```sh
python3 -I scripts/docs_site.py build
```

mdBook writes the book to `target/docs-site/docs/`. The build adds the landing
page, root 404 page, shared assets and Cloudflare's `_redirects` file at the root of
`target/docs-site`. Keep the old page URLs in `site/_redirects` when moving a
published page.

Deploy with `npx wrangler deploy`. For local layout verification at 320, 390,
820 and 1440 px, set `DOCS_REQUIRE_BROWSER=1` when running the build. CI requires
Chrome. The Cloudflare build skips the layout check when its image lacks Chrome.

One-time dashboard steps, done by the maintainer in Cloudflare:

- [ ] Open Workers & Pages, choose Create application, then Import a repository,
  and connect the GitHub repository `doyled-it/knacksack`.
- [ ] Name the Worker `knacksack-docs`, matching `wrangler.jsonc`. Set the
  production branch to `main`, the build command to
  `python3 -I scripts/docs_site.py build`, and the deploy command to
  `npx wrangler deploy`. Leave the root directory empty. Save and deploy.
- [ ] In the Worker, open Settings, then Domains & Routes, then Add, then
  Custom domain, and enter `knacksack.doyled-it.com`. `doyled-it.com` is already
  on Cloudflare, so the DNS record is created there.

Once connected, each merge to `main` rebuilds and redeploys the site. To check a
build locally, run the build command, then `npx wrangler dev`, and open the
address it prints.
