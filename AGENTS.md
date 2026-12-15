# knacksack

A package manager for agent skills and plugins, written in Rust. Two binaries ship from one crate: `knacksack` and the short `ks`. Licence AGPL-3.0-or-later.

## Build, test, lint

Run these from the repository root. All three must pass before a review or a pull request.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

- Develop with stable Rust (`rust-toolchain.toml`); the minimum supported version is 1.89 (`rust-version`, needed for `File::lock`). Always pass `--locked` to use the committed lockfile.
- Run the CLI with `cargo run -q --bin ks -- <args>` (or `--bin knacksack`).
- Tests never touch the real home directory or a real agent. Anything that runs an agent CLI runs under a scratch `HOME`.

## Layout

- `crates/knacksack`: the package. `src/lib.rs` has `run(args) -> ExitCode`; `src/bin/ks.rs` and `src/bin/knacksack.rs` only call it.
- `src/cli.rs`: the clap command tree (design 8.2) and global flags.
- `src/commands/mod.rs` dispatches commands through a match. Stubs share the `not_implemented` handler and exit 3. As a command gains behaviour, move it into its own module under `src/commands/` with the same dispatch signature.
- `src/author/` detects authoring folders, scans components, and prepares generated JSON. The `new`, `check`, `marketplace`, `version`, and `release` command modules use these helpers. Keep version edits under the package's temporary lock through rollback. Use the selected remote's tracking refs for release checks, redact remote credentials in output, and keep `--no-push` offline. Reuse the marketplace build preparation when checking for drift so both commands compare the same bytes. See [the authoring guide](docs/authoring.md).
- Sort only generated manifest fields. Keep the relative order of unmanaged JSON keys, including keys inside their values.
- Report check paths relative to the checked folder. Run the shared plugin checks for local marketplace entries and let the build comparison cover generated metadata. Probe remote entries only with `ks check --remote`. Bound each probe to 30 seconds, preserve explicit SSH environment overrides, and redact credentials from diagnostics. Default to both agent targets and apply each declared target list as a restriction.
- Keep contextual scaffolds under the rollback guard until any marketplace manifest update succeeds. Serialize marketplace scaffold edits with an advisory lock on `.ks-new.lock`. Refresh generated catalogs only through `ks marketplace build`.
- `crates/knacksack-index`: package checksums, source identities, name validation, and offline registry parsing and verification. Parse with the strict line reader and reject duplicate JSON keys. Keep the crate usable from WebAssembly. Keep network access, Git operations, and CLI diagnostics in `knacksack`, which re-exports the index modules and adapts locked packages for record comparison.
- `crates/registry-service` holds the publish service policy and archive reader. Keep these foundations offline. Check tarball limits across the archive, including entries outside the selected package. Treat static scan findings as flags, except the `undeclared hooks` and `undeclared mcp` flags, which hold a first publish and any version whose set of them differs from the latest non-yanked version's, as declared executables do. The `undeclared content` digest flag feeds that comparison (loading parts, files a plugin manifest names, and the provisional executable parts) so a changed file with the same name also holds. Keep the flag prefix in `knacksack_index::registry::UNDECLARED_CONTENT_FLAG`; `ks info` hides that flag unless `-v`, and `--json` keeps it.
- Load GitHub OIDC keys from the trusted GitHub adapter. Keep raw tokens out of proofs and errors. Use the repository owner's immutable GitHub IDs for both authentication methods.
- Recheck the recorded package IDs and pinned workflow during publishing. Assign the record timestamp at the actual index write, including after a hold. Keep executable selection aligned with the sandbox and registry client before deploying.
- Run one index writer against a store. Use conditional writes and commit meta last. If a write partially succeeds, freeze the writer and repair the store before unfreezing it.
- Keep workflows, replay IDs, holds and counters in private state. Verify operator signatures before applying a mutation. Recheck the package identity and workflow when releasing a hold.
- Pin OIDC workflows by repository and workflow file path across tag changes. Require device tokens issued to the registry OAuth app. Use the index writer's event serializer to enforce the package line limit.
- Open the registry writer with the service configuration to check consistency at startup. Bind operator signatures to the deployment, require the transfer threshold for redaction, and keep quota refunds in the original counter window.
- Refresh OIDC keys outside request handling so the service can verify and atomically claim each token before quota reservation or GitHub requests. Reserve 8 KiB of package-file space for takedowns and allow operator takedowns past the file cap.
- Keep registry trust settings in the global `registry.toml`. Restrict registry credentials to the configured origin and drop them on every redirect. Use a private, locked state directory per registry URL.
- Keep registry serial floors, the `generated_at` high-water mark and identity pins in the agent state folder, never the cache. Give each registry request and each state lock wait its own deadline.
- Before a write command asks for or sends any token, fetch and verify the registry's keys and meta against the pinned roots in the same run. Refuse write commands when `KNACKSACK_REGISTRY_URL` replaces the configured URL without `KNACKSACK_REGISTRY_ROOT_KEYS`. Take a device token only from the device flow for the configured OAuth client, and read no other token from the environment or from `gh`. An overridden URL drops the configured OAuth client and OIDC audience, which belong to the configured registry.
- A delisted registry package still resolves by its full name with a warning. A short name never selects it, and it still counts toward ambiguity.
- Treat registry ETags as transfer hints. Reverify cached bytes, write serial floors only after the full trust chain verifies, and use the signed snapshot time for short-name cooling.
- Sanitize human-facing registry text at the output boundary. Keep raw registry fields in JSON documents.
- Search names in the signed snapshot and fetch at most 20 matching package files. Keep info lookups separate from short-name selection and render powers using the verified index fields.
- Build publish requests from the peeled local tag and GitHub origin. Keep dry runs offline and bind authentication headers to their allowed origin.
- Include the minimum client version in registry metadata signatures.
- Each registry executable record carries its declared powers as a canonical `PowerTable` (`knacksack_index::powers`) that hashes to the powers digest. The caps (`MAX_POWER_ENTRIES`, `MAX_POWER_ENTRY_BYTES`, `MAX_POWER_TABLE_BYTES`) live there, and manifest validation, the index parser and the service all use them. The parser checks shape, order, caps and the digest, and never judges text, so widening `is_unsafe` or `is_unsafe_entry` cannot invalidate published lines. Use the narrow `is_unsafe` for prose and `is_unsafe_entry` for identifiers and declared entries. `ks search` also marks `[hook]` and `[mcp]` from the service's `undeclared hooks` and `undeclared mcp` flags. `output::powers` renders a table in plain words (`power_lines` is pure, for the install prompt to reuse), keeps entries inside backticks, and says the table is declared by the publisher and not enforced.
- `docs/proof/registry-client.md` is the quality gate transcript. Regenerate the harness sections with the ignored `registry_client::proof_tests` test (the command is in the file). The harness serves a signed sample registry over loopback HTTP, exists only in test builds, and must never become a runtime switch.
- Reject unsafe control and directional characters before writing registry events, including operator redactions and hold rejection reasons.
- Resolve registry short names only in the root manifest. Check every declared marketplace and the built-in marketplace before selecting a short name, including when a root entry shadows the built-in name. Prefer a matching locked registry locator.
- During registry-backed resolution, compare existing registry locks with the verified record. Read the commit from Git even on a tree cache hit and verify the manifest name, executable parts, and declared powers before writing the lock.
- `src/output/`: `colour`, `width`, `theme`, `status`, `diagnostic`, `json`. Every line a person or script sees goes through here.
- `src/manifest/`: ks.toml parse, validate and format-preserving edits (`ManifestDoc`, uses toml_edit). `src/lock/`: ks.lock types, hand-written deterministic writer, reader with version refusal and migration, approvals. `src/scope.rs`: project and global paths (`KNACKSACK_CONFIG_DIR` overrides the global folder; tests set it and never touch a real home).
- `src/git/`: system `git` access. `process` runs git by argv only, with no shell or tty, time and output caps, hooks disabled and submodule recursion off. Production removes a fixed list of `GIT_*` variables. Tests purge all inherited `GIT_*` variables. `remote` holds `FetchUrl`, the only way to give git a remote. `FetchUrl::Local` exists only under `cfg(test)`. `cache` holds `CacheRepo`, a bare repo per repository identity with a per-repo lock that defaults to 10 minutes. `ensure_commit` pins `refs/ks/<sha>`. `reader` turns a commit into checksum entries using git's recorded executable bits, and rejects submodules and trees that exceed its limits. `testutil` builds hermetic bare repos for tests. Requires git 2.30 or newer on the machine.
- `src/store/`: content-addressed store at `<cache>/store/v1/trees/<2hex>/<64hex>/`, keyed by the #10 checksum. The tree directory is the marker: there is no index file, and presence of a tree says nothing about agent installs (that state belongs to the installers). `add_tree` extracts into a private stage, recomputes the checksum from disk, then renames; an existing tree wins and is trusted by presence (`Store::verify` re-checks it). Refused paths: traversal, `.git` in any case, backslashes, symlink escapes, case or Unicode-fold collisions; Windows-only name rules apply on Windows and under `NamePolicy::Strict`. For collisions on every OS, apply NFC, Unicode lowercase with final sigma folded to small sigma, then NFC again. Windows refuses packages that contain symlinks.
- `src/marketplace/`: reads `.claude-plugin/marketplace.json` then `.agents/plugins/marketplace.json` from a git commit (never the network). Use a plugin's full `source` identity for the lock and its `repo` and `subdir` for the fetch request. A commit pin carries any declared ref as a fetch hint. Unsupported or invalid plugins are reported per plugin and never fail the others.
- `src/https_marketplace/` fetches raw marketplace manifests. Revalidate each redirect host and keep redirect queries out of diagnostics. Hash the original bytes, and verify the cached manifest before using its ETag or satisfying a locked read. Allow loopback HTTP only in unit tests (`cfg(test)`, never a runtime switch). Judge a plugin's transport by `FetchUrl::is_https`, not its canonical identity, because `git@github.com:o/r` has an https identity. Private-address checks are literal only; a name that resolves to a private address is not detected.
- Declare HTTPS marketplace manifests with `{ url = "https://host/path/marketplace.json" }` in the root `[marketplaces]` table. Keep the canonical URL internal to marketplace lookup and lock records. Verify the locked manifest before reusing the lock, and report plugin differences only against a cached body with the previous locked checksum. Reject drift under `--locked` before fetching plugin repositories.
- `src/fetch.rs`: `fetch_all` runs a bounded std-thread pool over `FetchRequest`s and verifies an expected checksum before anything is written to the store. Only commit targets can reuse an expected tree from the store without a git call. No async runtime, no printing from the library.
- `src/resolve/`: `version` models versions and pins, `solve` and `provider` adapt PubGrub, catalogs discover candidates, `explain` builds diagnostics, and `lockgen` materializes the lock. Keep the solver behind the `Catalog` trait. Memoise catalog discovery and use the shared catalog warning type. Fetch package trees through `fetch_all` and emit lock bytes through `Lock::write`. Keep PubGrub at 0.3 because 0.4 requires Rust 1.92. Refuse an older version when a newer candidate failed with a retryable error; skip only failures that retrying cannot fix. Never print a placeholder commit for a path package; describe it by path.
- `src/agents/`: one `Adapter` trait per agent (Claude Code, Codex), plus the shared pieces. `AgentEnv` carries the home, state folder, agent config folder overrides and a `CommandRunner`; nothing else in the module reads the process environment, and tests use the fake runner. `owned` reads only the marker (`owner.json` in the scope's state folder) so a no-op sync never starts an agent; `plan` is pure; `apply` is idempotent with a write-ahead marker; `verify` asks the agent and runs only after a change or in doctor. The state folder (`KNACKSACK_STATE_DIR`, else the per-OS data folder) holds generated marketplaces and is never touched by `ks cache clean`, because Claude loads plugins from the marketplace path. Build plugin directories through `agents::build` (files only, no symlinks, `without` applied, the later `knacksack exec` rewrite seam) and read hook and MCP ids only through `agents::parts` (hook id `<hooks file>:<event in snake_case>:<group>:<hook>`, MCP id is the server name). The first time a machine would install a package's hooks or MCP servers it asks once, even when the lock holds the approval; the one function that decides is `LocalTrust::local_approval_required`. Edit only entries the marker owns, and keep real-agent runs in ignored tests under a scratch HOME.
- `src/agents/codex/`: install through the Codex CLI. Record marketplace registrations, project enablement, and hook trust in the ownership marker. Verify the cache before writing hook trust and revoke owned trust when the store checksum changes. Keep cache writes in Codex, and run the ignored real-agent lifecycle test only in a scratch HOME. Replace only literal `${PLUGIN_ROOT}` tokens with the verified cache path and report any remaining variable expression as unsupported. Skip the whole plugin on Codex when it has hooks in two files, and state that in the message. Keep RPC stdin open while waiting for line-protocol output through the runner. Read `hooks/list` a second time before writing hook trust. For Codex hooks, #15 should call both `LocalTrust::record` and the Codex-specific `LocalTrust::confirm_hook` after one prompt when possible.
- Windows cannot observe executable bits on path packages. A path package containing executable files hashes differently on Windows than on macOS or Linux, so `ks lock --locked` fails on Windows for a lock made on either of those systems. Git packages use the file modes recorded in Git and are unaffected.
- Union dependency declarations from `ks.toml`, `plugin.json`, and the marketplace entry. Intersect all constraints for the same dependency and report conflicting sources for the same name. Read `[marketplaces]` only from the root manifest.
- `KNACKSACK_CACHE_DIR` overrides the cache folder (default `~/.cache/knacksack`, `~/Library/Caches/knacksack`, `%LOCALAPPDATA%\knacksack\cache`). Tests set it and never touch a real cache.
- `src/commands/self_update.rs` runs the binary updater. Its `release` and `install` modules handle release assets, checksum verification, and staged replacement.
- `tests/` contains assert_cmd integration tests. Clear the host environment with `env_clear` and preserve `SystemRoot` on Windows.

## Output and error style

- Data goes to stdout, messages to stderr. `--json` prints one JSON document to stdout and no status lines; a failure prints `{"status":"error","error":{...}}` on stdout and the human diagnostic on stderr.
- Clap usage errors (exit 2) write only to stderr, even with `--json`.
- Status line: bold green verb, count and noun, dim time ("Resolved 14 packages in 38ms"). Hidden by `--quiet` and `--json`.
- Diagnostic: `error: <headline>`, indented `cause:` lines, `help:` lines last with the exact command that fixes it. Warnings use a yellow `warning:` label with the same layout. Diagnostics are shown even with `--quiet`.
- Colour is decided once per stream: `--color`, then non-empty `NO_COLOR` (off), then `FORCE_COLOR` or `CLICOLOR_FORCE` (on), then terminal and `TERM` not `dumb`. 16 ANSI colours only, always paired with a word. No emoji, no unicode symbols.
- Width: `COLUMNS`, else the terminal size, else 80; wrapping is capped at 100 columns.
- Never split a path or a backticked command across lines in a `cause:` or `help:` line. A backticked span is one word, and a word longer than the width sits alone on its line, unbroken.
- `ks info` shows a 7-character commit and plain executable lines by default. Full commits, numeric IDs, raw executable IDs and digests are for `-v` and `--json`. `ks publish --dry-run` prints JSON only with `--json`.
- Apply the same colour and width rules to clap help and usage errors. Use the destination stream to decide colour and stderr to look up the wrapping width for both.
- Exit codes: 0 ok, 1 failure, 2 usage, 3 not implemented yet, 4 `--locked` would change the lock.
- Check the real output with `ks __style-demo` (hidden command, kept as the style conformance check).
- Add flags to a command in the issue that builds it; the global flags are `-g/--global`, `-q`, `-v`, `--json`, `--locked`, `--color`.
- `ks lock` prefers the existing lock and atomically replaces it only when resolution changes it. Keep the satisfying-lock path offline and refresh path checksums on it. With `--locked`, report a stale lock with exit 4 and leave it unwritten. Show warnings and notes even with `--quiet`. See [dependency resolution](docs/resolution.md).
- `ks self update --check` reports update availability without downloading assets or writing to the install directory. Cargo and Homebrew installs report their package manager upgrade command.
- Self update uses the canonical executable name (`ks` or `knacksack`, with `.exe` on Windows) and recognizes `CARGO_INSTALL_ROOT/bin` as Cargo-managed. Rename neither binary after installation.
- Treat a staging directory older than one hour as interrupted. Restore any binary backups before downloading a new release. Keep backups for manual recovery when restoration fails.
- Set `KS_RELEASE_BASE_URL` in debug and test builds to point the updater at a loopback release server. Release builds use the GitHub release URL.
- Self update verifies TLS with the OS certificate store and honors `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, and `NO_PROXY`.

## Formats and checksum

- The checksum byte layout is public: `docs/checksum.md` (with test vectors, also run by `docs/checksum-reference.py` in CI on Linux). Any change to the bytes needs a new domain tag version and new vectors. The lock format is in `docs/lock.md`. The registry index format is in `docs/registry-index.md`; it agrees the source string, `via` locator and checksum fields, so neither format is draft. A change to the index format needs a new `v` and path.
- The executable-parts rule lives in `knacksack_index::executable` with vectors in `docs/executable-parts.md` (also run by `docs/checksum-reference.py` in CI). It is provisional until the powers issue (#17) fixes it. Every consumer calls that function; a change to the selection or the bytes needs new vectors.
- Hash the exact bytes served for `snapshot.json` and verify individual index files against their snapshot entries. Keep keys and snapshot parsing offline and preserve their specified signing bytes.
- The lock records requested agent targets, never what is present on a machine. Package-folder `ks.toml` files declare dependencies but get no lock; locks live only at project and global roots.
- An approval in the lock is kind, id, the exec digest and a digest of the declared powers. An adapter never copies strings from the lock into an agent's config; agent state is re-read from the agent after install.
- Edits to a user's `ks.toml` go through `ManifestDoc` so comments, order and line endings survive. The lock is always rewritten whole by the deterministic writer.

## Working conventions

- Test first: write a failing test, then the code. Renderers take a `Theme` and a writer so tests assert exact strings.
- Conventional Commits. Work on a feature branch and open a pull request to `main`; never push to `main`.
- Design notes and plans live in the gitignored `docs/superpowers/` folder and are never committed.
- Prose and comments: plain sentences, no em dashes, no emoji.
- Dependencies: add only what the issue needs, in `[workspace.dependencies]`.

## CI

`.github/workflows/ci.yml` runs fmt, clippy and tests on six runners. Required checks for branch protection (set by the maintainer): `test (macos-arm64)`, `test (macos-x86_64)`, `test (linux-x86_64)`, `test (linux-arm64)`, `test (windows-x86_64)`, `test (windows-arm64)`. Actions are pinned by commit SHA.

- Keep the six required check names stable. The separate `crate-package` job checks crate packaging and a publish dry run. The `lint` job runs Actionlint, ShellCheck and the release fixture tests.
- Run `scripts/test-package.sh` and `scripts/test-formula.sh` after changing archive or formula generation. Follow [RELEASING.md](RELEASING.md) for the release workflow and approval steps.
