# knacksack: for Michael to double-check

Michael is away (from 2026-12-11) and asked that work not stop for questions. Root makes every call itself and lists here what he should double-check when he is back. Any session that picks this up, on any machine, reads this file first, then roadmap.json, and asks Michael about the open items below before anything else.

## How to pick this up

- Roadmap: `docs/superpowers/roadmap/roadmap.json` (canonical, root writes it) and `roadmap.html` beside it. Validate, render and sync with the roadmap skill.
- Issues: https://github.com/doyled-it/knacksack/issues (epics #1 to #7, work #8 to #27).
- Orca run on the work Mac: `run_71625ef9f16b`. Epic leads run there as kept-open workers; they are not visible from another machine.
- The approved design is committed at `docs/superpowers/specs/2026-12-11-knacksack-design.md` (Michael's explicit exception to his no-design-docs rule, 2026-12-11). Section 12 holds the decisions made since approval. Epic leads' own issue designs stay local in their worktrees.
- Push over SSH (`git@github.com:doyled-it/knacksack.git`): the work Mac's gh token lacks the workflow scope. main is protected: six CI checks and a pull request.
- Standing authority while away: merge and push when tests and reviews pass per the development loop. Root passes D and U gates as provisional calls, listed below. No irreversible outward steps.

## Questions for Michael

None open yet.

## Provisional calls to double-check

Each was made by root (or an epic lead, confirmed by root) without Michael. Newest last.

- 2026-12-11, agent proof (#8): Claude Code ignores a marketplace declared only in a project's `.claude/settings.json`. Root ruled that the Claude adapter registers each generated marketplace in the user's own Claude settings and enables plugins per project (fallback: `claude plugin marketplace add --scope project`). Branch: merged in PR 29, `docs/proof/agent-assumptions.md`.

- 2026-12-11, publishing the design and roadmap in this public repo: root replaced colleague names with "two co-developers" and generalized two references to internal projects in the committed copies and in issue #26. Restore them if they were meant to be public.

- 2026-12-11, #10 manifest and lock (PR 32), the lead's calls confirmed by root:
  1. An approval in the lock records the kind, id, a digest of the executable parts and a digest of the declared powers, so widening a hook's declared powers voids its approval. Alternative: executable digest only.
  2. Marketplace dependencies with a version are not forced to "*" or a pin; the resolver decides. Design 8.6 named git and marketplace sources. Alternative: enforce the rule for marketplaces too.
  3. ssh URLs map to https identities only for github.com, gitlab.com, bitbucket.org and codeberg.org. A self-hosted GitLab reached by both ssh and https gets two identities. Alternative: an alias table in ks.toml.
  4. Outside the home folder and with no .git, project discovery checks only the starting folder, so a planted /tmp/ks.toml is never adopted from a deeper folder. Alternative: walk to the filesystem root.
  5. ks.toml edits refuse files with mixed line endings and roll back any edit that would make the file invalid. Alternative: best-effort edits.
  6. Path dependencies lock without a commit and checksum the working folder, which can differ from a git checkout under autocrlf.
  Still DRAFT until the resolver (#12) and the registry index (#21) agree: the source string, the registry "via" locator and the checksum fields (docs/checksum.md, docs/lock.md).
  Root also replaced an internal hostname in a test fixture with git.example.org.

- 2026-12-11, #19 authoring kit design (provisional D gate by root): ks.toml gains a [marketplace] table listing local plugins; `ks marketplace build` writes both agents' marketplace and plugin files in place, keeping keys it does not manage; `ks check` exits 0 on warnings only; Codex category and policy defaults are copied from the proof fixture; Claude-only hook events are not warned on Codex.
- 2026-12-11, roadmap Version 2 (root, scope change): new issue "Re-export git plugins in marketplace build" in the authoring epic, and dogfood #26 depends on it. Reason: #19 covers local plugins only, and the doyled-it marketplace re-exports plugins from other git repos.

- 2026-12-11, #11 sources and store design (provisional D gate by root, after a fresh-agent stress test): knacksack shells out to the system git (so the user's credentials, proxies and config apply; git 2.30 or newer is required); packages with symlinks are refused on Windows; paths that Windows or macOS cannot store are refused on every OS; no presence index yet (the store folder is the marker); minimum Rust version 1.89.
- 2026-12-11, scope change (root): HTTPS URL marketplaces are deferred out of #11 to a new issue "Read marketplaces from HTTPS URLs", which nothing in v1 depends on. Every marketplace seen so far is a git repo.
- 2026-12-11, #24 (root ruling): `ks self update` must trust the operating system's certificate store and honour proxy settings, because bundled certificate roots fail behind TLS-inspecting proxies.

- 2026-12-11, #19 authoring kit (PR 39, merged), the lead's calls confirmed by root: the [marketplace] table lists plugin paths only (no auto-discovery); `ks marketplace build` writes files in place, keeps unknown top-level keys but owns the plugins array and owner entries wholesale; Codex category "Productivity" and policy AVAILABLE and ON_INSTALL come from one observed fixture; no warning for Claude-only hook events on Codex; `ks check` exits 0 on warnings only; both agents are targets by default; plugin.json name or version disagreeing with ks.toml is an error; SKILL.md frontmatter is read for single-line name and description only; `--standalone` makes a standalone skill inside a plugin; `ks new --skill` at a marketplace root makes a standalone folder; new plugins go to the folder existing entries share, else plugins/; a file lock during `ks new` raised the minimum Rust to 1.89. Root review found and the lead fixed two gaps before merge: marketplace checks now include every listed plugin, and `ks new` places plugins and skills inside the marketplace or plugin it runs in.

- 2026-12-11, #20 `ks version` and `ks release` design (provisional D gate by root, after a fresh-agent stress test): no confirmation prompt before pushing a tag (--dry-run exists); the tag is pushed before the host release, and a rerun only creates the missing release; the host (GitHub or GitLab) is guessed from the remote URL, else --host is required; HEAD must already be on a pushed branch; `ks version` also takes an exact version for prereleases (root's addition); on Windows CI covers only the dry-run and tag-only paths.
- 2026-12-11, #24 binaries and self update (PR 33), the lead's calls confirmed by root: a hand-written release workflow instead of cargo-dist; in-process self update with new free crates; unsigned macOS and Windows binaries; self update trusts the OS certificate store and proxy settings; a third approval environment, github-release, guards the GitHub Release step. Before anyone pushes a v tag, create the github-release, crates-io and homebrew environments with required reviewers: GitHub creates a missing environment without protection, so a tag push would publish the GitHub Release unguarded.
- 2026-12-11, #21 registry index design (provisional D gate by root, after a fresh-agent attack-lens stress test): a static sparse index with one append-only event log per package; the index snapshot is signed (ed25519, with serial and expiry) from v1, with verification added in #23; a 7-day cooling period from a package's first publish before its short name resolves; v1 accepts only github.com sources whose owner matches the registry owner; a yank for malware makes locked installs fail. Who holds the registry signing key and how it rotates is left for Michael (#22).
- 2026-12-11, #24 verification by root: the release workflow's dry run on main (run 48905143375) built all six archives and SHA256SUMS and skipped every publishing job. Root verified the checksums, ran the macOS arm64 binary, and ran the static Linux arm64 binary in a bare Alpine container. Not yet exercised: Windows PowerShell 5.1 install, the x86_64 builds on real hardware, Homebrew.

- 2026-12-11, #35 re-export git plugins (provisional D gate by root, after a fresh-agent stress test and a real-agent check that both Claude Code and Codex install git-subdir and url plugin sources): remote entries must be pinned by rev or tag unless `unpinned = true`; tag-only pins warn; `ks check --remote` (opt-in) runs git ls-remote; an entry's name must match the remote plugin's own name, which ks cannot verify.
- 2026-12-11, #20 `ks version` and `ks release` (PR 43, merged), the lead's calls confirmed by root: no confirmation prompt before pushing a tag; the tag is pushed before the host release, with a resume rule; GitHub or GitLab is guessed from the remote URL (gitlab.com or gitlab.* hosts, github.com), else --host is required; HEAD must be on the remote's tracking refs from the last fetch; prereleases need an exact version; Windows CI covers only the dry-run and tag-only paths. The lead once ran `codex --version` against the real home while looking for the binary (read only, nothing changed).
- 2026-12-11, #21 registry index (PR 46), the lead's calls confirmed by root: signing is in the v1 format (key custody and rotation left to #22); cooling is 7 days from first publish, using the later of the local clock and the snapshot time; a lock entry with a registry locator must have a github.com source (stricter than before); registry name must equal the manifest name and the lock name must equal the locator name; malware yanks cannot be undone and fail locked installs; delisted packages still resolve by full owner/name with a warning; record executables must match lock approvals exactly; owner and repo are bound by numeric GitHub ids and change only through a service-signed transfer; dependencies in a record must be full git sources; name-skeleton collisions (ignoring - _ .) are refused only within one owner, and no reserved-name or edit-distance check exists yet (left to #22). docs/lock.md and docs/checksum.md are no longer DRAFT.
- 2026-12-11, #35 re-export git plugins (PR 47), the lead's calls confirmed by root: remote entries need a rev or tag pin unless `unpinned = true`; tag-only pins warn; ref comes from tag and sha from rev, no branch pins; `ks check --remote` uses git ls-remote with a 30 second timeout; the entry name is not verified against the remote plugin; remote plugin contents are not checked. Root changed one call: credentials in a remote URL are an error, not a warning, so a token can never land in committed marketplace files.
- 2026-12-11, #22 registry service design (provisional D gate by root, after a fresh-agent attack-lens stress test): Cloudflare Workers with R2 and one Durable Object, at $5 a month on the paid plan (needed for tarball hashing CPU), with a native-binary fallback; nothing is deployed or paid for. New crates knacksack-index and registry-service; new dependencies ed25519-dalek, base64, rsa. Two-tier signing (offline root key, online delegated key). A 24-hour hold on first publishes with hooks or MCP servers and on changes to them, and a 14-day minimum GitHub account age for first publishes. One operator signature for malware-yank, delist and redact, two for transfers. The lead found a gap in its own #21 format (a sparse client could not verify one file against root_digest) and fixes it with a signed snapshot listing every file's digest.

## Waiting for Michael's go (outward steps)

- #24 distribution: everything in RELEASING.md. First create the github-release, crates-io and homebrew environments with required reviewers, then the tap repo `doyled-it/homebrew-knacksack`, the tap token and crates.io token, then the first tag. Nothing outward has been done.
- #22 registry service: the operator checklist in docs/registry-service.md (once merged): hosting account and the $5 a month plan, the offline root key and online key custody and rotation, operator keys, the domain, an abuse contact and the takedown procedure.
- #21 registry index: the U gate (your approval of the published index format).

## Nits accepted without a fix

- #9 (PR 28): help columns are ragged between the Install, Author and Housekeeping groups; two more cosmetic help nits from review.
