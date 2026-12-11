# knacksack design

Date: 2026-12-11. Owner: Michael Doyle, with Guido and Scot as co-developers.

Status: approved by Michael on 2026-12-11 (registry may slip to v1.1 behind a fixed index format). Lives in docs/superpowers/specs/, gitignored, never committed.

Inputs: `skill-package-manager.md`, `skill-package-manager-prior-art.md`, `apm-test.md` and `skill-registry-research.md` in this folder.

## 1. What it is and why

knacksack is a package manager for agent skills and plugins, written in Rust. It is published on crates.io as `knacksack`, and its command is `ks`. It installs, updates and removes skills and plugins for coding agents (Claude Code and Codex first), resolves their dependencies, records exactly what is installed in a lock file, and helps authors create, check, version and publish them.

It exists because the agents' own plugin systems leave five problems that hurt us while we consolidated the doyled-it skills:

1. A plugin cannot depend on a plugin from another marketplace without that marketplace being added and allowlisted by hand.
2. Codex ignores plugin dependencies entirely.
3. Third-party marketplaces do not update on their own.
4. The same plugin offered by two marketplaces installs twice and loads twice.
5. A skill has no way to declare what it depends on.

Our marketplace works around these by hand: it re-exports other people's plugins through one marketplace, and our installer expands dependencies for Codex with `scripts/plugin-set.cjs`. Tools that exist today (Microsoft APM, skillcask, agpm, the Vercel `skills` CLI) each solve part of this. APM, the closest, installs Codex skills as loose folders, so hooks, agents, commands and MCP servers in a plugin never reach Codex.

Michael's bar is how uv and cargo feel. In his words: fast, the CLI can easily manage everything, lock files and a human-readable manifest like `pyproject.toml`, clean and colourful CLI statuses. He also chose "instant and boring", "errors that teach" and "everything in one tool".

## 2. Who it is for

Public from day one. Anyone who uses Claude Code or Codex and installs skills or plugins from more than one place, and anyone who writes and ships them. The first real users are Michael, Guido and Scot and the doyled-it marketplace, which knacksack should be able to manage end to end by the first release.

## 3. Goals

- One CLI covers the whole life of a package for both people who install and people who author.
- Global packages and project packages are both first-class, with the same commands and a flag to pick the scope.
- A no-op `ks sync` (nothing changed) finishes in under 100 ms on a warm machine. Network work runs in parallel. A no-op compares the lock with knacksack's own store and marker files only; it does not ask the agents. `ks doctor` and any sync that changes something check the agents themselves (stress-test finding).
- Every install is reproducible from a lock file, and `--locked` fails if the lock would change.
- Errors say what went wrong, why, and the exact command that fixes it.
- Everything a plugin carries (skills, agents, commands, hooks, MCP servers) reaches every agent that supports it.
- Runs on macOS, Linux and Windows, on x86_64 and ARM64.
- Packages come from git repositories, existing Claude Code and Codex marketplaces, and the knacksack registry.

## 4. Non-goals

- Hosting package files. The registry stores metadata and checksums; files stay in the authors' repositories or releases.
- Replacing the agents' plugin loaders. knacksack prepares and enables packages; the agents still load them.
- Agents beyond Claude Code and Codex in v1. The adapter interface must make adding one a contained piece of work, and the design should not assume two agents anywhere outside the adapters.
- A graphical interface.

## 5. Anti-goals (failure even if it works)

- Corrupting or silently changing someone's agent setup. knacksack touches only what it owns and what it was told to change, and can always explain why something is installed.
- Writing the agents' internal state files (`~/.claude/plugins/installed_plugins.json`, Codex plugin caches). Those formats carry no stability promise.
- A slow or chatty no-op. Rerunning a command that has nothing to do must be instant and quiet.
- Changing what is installed without the lock file saying so.
- Breaking the manifest or lock format without a migration. Before 1.0 the format may change, but `ks` must read the previous format and rewrite it.

## 6. Constraints

- Rust, stable toolchain. Published to crates.io as `knacksack`. It ships two binaries, `knacksack` and the short `ks`, so docs, scripts and hooks can always use the unambiguous name. A small `ks` crate (a secret vault CLI) exists; a PATH clash on `ks` alone is an accepted risk.
- Public repository `doyled-it/knacksack` on GitHub, licensed AGPL-3.0-or-later (Michael's decision). The network clause also covers the registry service.
- Only documented agent surfaces: Claude Code's marketplace format, `extraKnownMarketplaces` and `enabledPlugins` settings at user and project scope, and its `claude plugin` commands; Codex's marketplace format, `config.toml` plugin and marketplace tables, and its `codex plugin` commands.
- Reads the plugin and marketplace formats that exist today (`.claude-plugin/plugin.json`, `.claude-plugin/marketplace.json`, `.codex-plugin/plugin.json`, bare SKILL.md folders) without asking authors to change anything.
- Registry operating cost stays within free tiers at small scale (target $0 to $5 a month).
- Tests never touch a real home directory. Anything that runs a real agent CLI runs under a scratch HOME.

## 7. Approaches considered

| | How packages reach an agent | Trade-off | Decision |
|---|---|---|---|
| A. Drive the agent CLIs | Resolve and lock, then run `claude plugin install` and `codex plugin add` per package | Simple and keeps every native feature, but only as fast and reliable as those CLIs; a no-op still asks every agent; Codex's list call can hang | Rejected |
| B. Write agent files directly | Copy into agent caches and edit their state files | Fastest, but builds on internal formats that can change any release | Rejected |
| C. Store plus generated marketplace | Own content-addressed store; a generated local marketplace per scope; enable through documented settings; agent CLIs only when something changes | Fast, keeps native features, stays on documented surfaces, dedup for free; the most design work | **Chosen by Michael** |

## 8. Decided design

### 8.1 Manifest and lock

- Project manifest `ks.toml` at the project root, project lock `ks.lock` next to it. Global manifest and lock in the user config folder (`~/.config/knacksack/` on Linux and macOS, `%APPDATA%\knacksack\` on Windows). Both are TOML and meant to be read and edited by people.
- The same `ks.toml` format describes a package an author ships (a `[package]` table with name, version, description, licence, the agents it supports) and the packages a project or user wants (a `[dependencies]` table). A file can have both, like `Cargo.toml`.
- Dependencies name a package and a version requirement, with an optional source: `superpowers = "^7"`, `roadmap = { git = "https://github.com/doyled-it/doyled-it-skills", subdir = "plugins/roadmap", version = "^1.3" }`, `security = { marketplace = "claude-plugins-official", version = "*" }`.
- Agent targeting: by default a package goes to every agent it supports that is present on the machine. `[agents]` in the manifest, or `--agent claude,codex`, narrows it.
- The lock records for every package: name, version, canonical source (URL plus subdirectory), commit, content checksum (sha256 of the normalized tree), its dependencies, and which agents and scopes it was enabled for.

### 8.2 Commands

People who install: `ks init`, `ks add`, `ks remove`, `ks sync`, `ks lock`, `ks update [pkg]`, `ks outdated`, `ks tree`, `ks why <pkg>`, `ks list`, `ks search`, `ks info <pkg>`, `ks doctor`, `ks adopt`.

People who author: `ks new --skill|--plugin|--marketplace`, `ks check`, `ks version <bump>`, `ks release`, `ks publish`, `ks marketplace build`.

Housekeeping: `ks self update`, `ks cache clean`, `ks completions <shell>`.

- `--global` (`-g`) switches any command from the project to the global manifest.
- `ks add` edits the manifest, resolves, locks and syncs in one step, like `uv add`.
- `ks adopt` imports what is already installed through the agents' own commands into a manifest, so existing users can switch without reinstalling by hand.
- `ks doctor` reports duplicate copies, stale marketplaces, disabled plugins and anything installed outside knacksack, with the command to fix each.
- `ks marketplace build` writes `.claude-plugin/marketplace.json` and the Codex marketplace file from `ks.toml`, so authors keep one source of truth (this replaces our `plugin-set.cjs` and hand-edited `marketplace.json`).
- `ks release` bumps the version, tags (`v1.2.3`, or `<plugin>--v1.2.3` inside a multi-plugin repository, matching Claude Code's convention) and creates the GitHub release; `ks publish` registers the tag with the registry.

### 8.3 Resolution and identity

- A package's identity is its canonical source plus subdirectory, not the marketplace it was found through. Two marketplaces offering the same source resolve to one package. Two different sources with the same name are a clear error that names both and shows how to pick one.
- Versions come from git tags (semver). A marketplace entry without a version resolves to the commit its marketplace points at.
- Existing dependency declarations are honoured: bare-string and `{name, marketplace}` entries in `plugin.json` and `marketplace.json`, resolved against the marketplace the parent came from.
- Resolution uses the PubGrub algorithm (the `pubgrub` crate uv uses), which gives readable explanations when a set of requirements cannot be met. (Builder's call to confirm the crate.)
- Cross-marketplace dependencies resolve without anyone adding or allowlisting the other marketplace by hand. knacksack's generated marketplace contains every resolved package, so the agent sees one marketplace with no cross-marketplace links left.

### 8.4 Store and agent adapters

- Content-addressed store in the user cache folder: each package version is downloaded once, keyed by checksum, and shared by every scope and project that uses it.
- One adapter per agent behind a common interface: detect the agent and its version, list the scopes it supports, materialize a scope's generated marketplace, enable and disable packages, and verify the result.
- Claude Code: knacksack generates a local directory marketplace per scope, registers it through `extraKnownMarketplaces` (user settings for global, `.claude/settings.json` for a project) and enables packages through `enabledPlugins`. It calls `claude plugin` only when the set of packages changes.
- Codex: a generated local marketplace per scope, registered with `codex plugin marketplace add <path>` and installed with `codex plugin add`, called only for changes. Plugins go in as Codex plugins, never loose skill folders.
- A plain SKILL.md package (no plugin manifest) is wrapped in a generated plugin for each agent, so it gets the same lifecycle.
- knacksack never edits or removes anything it did not create, except when the user runs an explicit command (`ks adopt`, `ks remove`).

### 8.5 Registry

- Names in the registry are namespaced by GitHub owner: `doyled-it/roadmap`. `ks add roadmap` works when the short name is unambiguous across the user's sources; otherwise the error lists the full names.
- Publish needs no pull request and no stored secret. `ks publish` (or a GitHub Actions step) sends the tag to a small serverless function. The function checks the caller controls the repository, either through GitHub Actions OIDC (trusted publishing, like PyPI and JSR) or through a GitHub device-flow sign-in from the CLI. It then verifies the tag's checksum and appends the version to a static index.
- The index is static files on a CDN (one file per package, fetched with conditional requests, like the crates.io sparse index). Package files stay in the author's repository or release; the client verifies every download against the index checksum.
- Versions are immutable. An author can yank a version; we can yank or delist for abuse. The publish function runs basic static checks (manifest validity, executable hooks flagged) and the index records the results.
- Hosting: Cloudflare (Workers and static assets or R2), within free tiers at small scale.
- The registry ships in v1 (Michael's decision), including short-name lookup. It is its own stream of work with its own security review, and its index schema is agreed before the client's lock format is frozen. Building it waits for the section 10 proof, since a failed proof changes what the registry must describe.
- Short names only resolve to the registry when they are unambiguous across the user's sources, and never to a registry entry younger than a cooling period (a few days) unless the user names it in full. This blocks a new entry from shadowing a marketplace name (dependency confusion) and gives takedowns time to work (stress-test finding).

### 8.6 Versions for sources without tags (my call)

- Most plugins in the wild have no version tags. A package from a git source or marketplace with no semver tag is locked to a commit, the way cargo and uv lock git dependencies.
- In the manifest it can only be required as `*` or pinned with `rev = "<commit>"`, `branch = "<name>"` or `tag = "<name>"`. The resolver treats it as one fixed candidate.
- `ks update <pkg>` moves it to the newest commit on the tracked branch (the marketplace's pointer, or the repository's default branch). `ks outdated` shows how many commits behind it is.
- A tagged package follows normal semver requirements.

### 8.7 Agent support (my call)

- Support is detected from what the package contains (`.claude-plugin/`, `.codex-plugin/`, a bare SKILL.md) and can be narrowed by `[package].agents`.
- When an agent can load a plugin but ignores some of its parts (a Claude-only hook event on Codex, say), knacksack installs it and prints one warning naming what that agent ignores.
- A package with nothing an agent can load is skipped for that agent with a note. Its dependencies still install where they apply.

### 8.8 Ownership and adopt (my call)

- knacksack records what it owns in the lock and in a marker file inside each generated marketplace. It only edits settings entries that point at its own marketplaces.
- Edits to `settings.json` and `config.toml` preserve the user's formatting, key order and comments (format-preserving TOML editing).
- `ks adopt` shows a dry run first. Then, per package, it installs the knacksack copy, verifies the agent loads it, and only then uninstalls the native copy, so no step leaves duplicates or a gap.

### 8.9 Hosts and credentials (my call)

- Installing works from any git host, public or private, using the system's git credentials (SSH keys, credential helpers). MITRE GitLab users install from it like anyone else.
- `ks release` supports GitHub and GitLab releases.
- Registry publishing is GitHub-only in v1, because trusted publishing and GitHub sign-in are how the registry proves ownership and a public registry cannot reach private hosts. A GitLab.com path can follow.

### 8.10 Trust, plain summaries and partial installs (Michael's decisions)

- Ask once, remember. The first time a package (direct or pulled in by a dependency) adds a hook or MCP server, `ks` shows what it runs and asks. The answer goes in the lock, so teammates and CI running with `--locked` are not asked again. In a non-interactive run, new executable content fails unless the run passes `--trust`.
- An approval in the lock is tied to a checksum of the exact executable parts it approved, not a yes/no flag. If a hook or MCP server's files change, the approval no longer matches and `ks` asks again. `ks check` and `ks diff` call out lock changes that add approvals, so a lock edited in a pull request cannot slip in trust unnoticed (stress-test finding).
- Ask only when something changes. An update that adds or changes a hook or MCP server asks again and shows the difference ("now also runs X before every tool call"). An update that changes only skills or text does not ask. This keeps prompts rare, so people read them instead of pressing yes out of habit.
- Declared and enforced powers (Michael's decision). A package declares what its hooks and MCP servers may do in `ks.toml`, per hook or server: files it may read and write (`fs.read`, `fs.write`, as paths with `~` and project-relative forms), hosts it may reach (`net`), environment variables it may see (`env`), and programs it may start (`exec`).
- Every prompt, `ks info` and `ks why` turn the declaration into plain lines a person can judge without reading code, for example: "superpowers 7.0.2: 14 skills. 1 hook, runs when a session starts: reads files in this project, reads ~/.claude/projects, talks to no servers, writes nothing, sees no secrets." Anything undeclared is shown in red as "can read and write anything and talk to any server".
- knacksack makes the declaration true. In its generated copy of each plugin it rewrites every hook and stdio MCP server command to run through `knacksack exec`, which starts the original command inside the operating system's sandbox (Seatbelt on macOS; bubblewrap or Landlock on Linux) with only the declared paths, and routes network traffic through a local proxy that allows only the declared hosts (the pattern our cui-harnesses launchers use). On Windows the summary says "declared, not enforced on Windows" until a sandbox is added there.
- A remote (URL) MCP server is reached by the agent itself, so knacksack can only show and pin the URL; the summary says so.
- The registry runs a static scan as a second net and flags code that appears to do more than it declares (a network call with no `net`, a write outside `fs.write`).
- Enforcement must not break hooks: the wrapper passes stdin, stdout, exit codes and the agent's environment variables through unchanged, and adds little latency, because some hooks run before every tool call (target: under 50 ms per launch with a native sandbox call, relaxed from 20 ms by Michael on 2026-12-11 after the agent proof measured 11 to 44 ms).
- Partial installs. Any dependency can leave out parts of a package and still install the rest, for example `superpowers = { version = "^7", without = ["hooks", "skills/brainstorming"] }` or `tools = { version = "^2", without = ["mcp:github"] }`. knacksack builds the trimmed copy in its generated marketplace, so the agent never sees the excluded parts. `ks add` and the trust prompt offer "install without these" as a choice. The lock records what was excluded, and `ks check` warns when an excluded part is referenced by a remaining skill.

### 8.11 Where dependencies are declared (Michael's decision)

- Any package folder, a single skill or a whole plugin, may hold a `ks.toml` with `[package]` and `[dependencies]`. SKILL.md stays exactly as the agent skills spec defines it.
- Existing declarations in `plugin.json` and `marketplace.json` are still honoured (8.3).

### 8.12 Checksums (my call)

- The checksum is computed over the files of the git commit, not the working tree: paths sorted, file bytes as committed, the executable bit, and symlink targets; `.git` excluded. This avoids line-ending and checkout differences on Windows.
- The algorithm is written up as a short public spec in the repository before the registry or lock format is frozen, because both sides must compute it identically.

### 8.13 Output and errors

- Status lines in the style of uv: a coloured verb, a count and a time ("Resolved 14 packages in 38ms", "Installed 3 packages"). Respects `NO_COLOR` and terminal width; `--quiet`, `--verbose` and `--json` on every command.
- Errors carry a short headline, the cause, and a `help:` line with the command that fixes it, in the style of rustc and uv diagnostics.

### 8.14 Distribution

- `cargo install knacksack`, prebuilt binaries for the six OS and architecture pairs on GitHub Releases, a one-line install script, a Homebrew tap, and `ks self update`.
- A docs site with getting started, commands, the manifest and lock reference, an authoring guide and a migration guide from the agents' own commands.

## 9. Left to the builder

- Crate choices beyond PubGrub (CLI parsing, TOML, HTTP, git: libgit2 bindings, gitoxide or shelling out to `git`), the store layout, the exact lock schema, and the binary release tooling.
- The exact generated-marketplace layout per agent, within the documented formats.
- How agents notice changes without a restart, and what `ks sync` prints when a restart is needed.
- Docs site tooling.

## 10. What the build must check first

These assumptions carry the design. The first piece of work proves or disproves each with a real agent under a scratch HOME. It is a gating issue on the roadmap: nothing that depends on approach C starts until it reports. If assumption 1, 3 or 4 fails, the work stops and comes back to Michael with the evidence and the options (for example approach A for that agent) before anything is rebuilt (my call):

1. Claude Code installs and loads plugins from a local directory marketplace registered through `extraKnownMarketplaces` and enabled through `enabledPlugins`, at user and project scope, without interactive prompts that break automation.
2. Codex has a project-scope equivalent for plugins and marketplaces. If it does not, Codex project packages install at user scope and knacksack records which projects asked for them.
3. Both agents load a plugin whose files live in a folder knacksack manages and can replace in place when versions change.
4. Hooks, agents, commands and MCP servers in a plugin work on Codex when installed as a Codex plugin from a generated marketplace.
5. Hooks and stdio MCP servers still work when their commands are rewritten to run through `knacksack exec` in a sandbox, on both agents, with acceptable latency. If not, enforcement falls back to declared and cross-checked (scan only) for that agent, and Michael decides.

## 11. Success

- The doyled-it marketplace is authored with `ks` (`ks marketplace build` replaces `plugin-set.cjs` and the hand-edited `marketplace.json`) and published to the registry.
- Michael, Guido and Scot manage their global and project skills with `ks`, and agentic-dev-setup calls `ks` instead of driving the agent CLIs itself.
- A no-op `ks sync` stays under 100 ms, and a fresh machine reaches the same set from a lock file with one command.

## 12. Decisions after the agent proof

- 2026-12-11, Michael: Codex has no agents component in plugins. knacksack installs plugins that carry agents on Codex and warns once that agents are ignored there (8.7). No conversion to skills, no edits to Codex agent roles.
- 2026-12-11, Michael: Codex starts plugin hooks untrusted until a hash is recorded in `hooks.state` in its config.toml. After the user approves a hook in knacksack's own prompt (approval keyed to the code checksum), knacksack writes that trust record for hooks it installed only, and removes it on uninstall. This is the one sanctioned write outside the plugin and marketplace settings.
- Proof findings for the Codex adapter: Codex has no project-scope install (project scope works through a trusted project's .codex/config.toml enable overrides and a repo-local .agents/plugins/marketplace.json); Codex serves its own cache copy, so an in-place version swap needs one `codex plugin add`; MCP args are not variable-expanded, so the Codex copy needs its own MCP file with cwd "." and relative paths; Claude commands become Codex skills automatically.
- 2026-12-11, Michael (U gate on the agent proof): verdicts approved; the sandbox target is under 50 ms per launch.
- 2026-12-11, Michael (D gate on #10): the lock's per-package agents field records the agents requested, never what is installed on one machine; a ks.toml in a package folder declares dependencies but gets no lock (locks live at project and global roots only); approvals record both the executable-parts digest and a digest of the declared powers.
