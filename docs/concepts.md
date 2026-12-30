<!-- diataxis: explanation -->

# How knacksack works

`ks.toml` declares what your project needs. Commit [`ks.lock`](lock.md) so others install the same bytes.

- The lock covers the full dependency graph. See [what resolution records](resolution.md).
- Resolution fails and names both when two distinct sources share a name. See [how sources and names are matched](resolution.md#package-sources-and-names).

## The agents are told what to load

`ks` builds both agents’ plugin folders from the same files.

- Ownership records limit edits to managed entries.
- Tree checksums let sync reconcile installed files against the lock offline.

![A project using knacksack](diagrams/project.svg)

1. `ks` resolves the requirements in `ks.toml` and records the choices in `ks.lock`.
2. The lock identifies each source and tree checksum. `ks` fetches the chosen trees as needed and checks them against the lock.
3. `ks` builds plugin folders for each agent in its state directory. It leaves out excluded parts and sandboxes eligible commands.
4. Claude Code uses a generated directory marketplace and project-local settings. Codex installs through its CLI.
5. `ks` records what it installed.

## Code that runs needs your say-so

`ks` asks before new executable parts run, and the [lock records approvals](lock.md#approval-entries).

- Updates ask again when executable definitions, declared powers, or runnable code change.
- See [what the review shows and how to respond](manage-packages.md#confirm-executable-parts).
- See [which commands the sandbox can wrap on macOS and Linux](sandbox.md).

## What `ks sync` does

![What ks sync does](diagrams/sync.svg)

1. Run one sync at a time for the same project or user scope. If everything is up to date, sync can stop without fetching packages or running an agent process.
2. Reuse a valid lock or resolve dependencies again. Fetch missing packages, check their contents, and test the sandbox if the installation needs new sandboxed commands.
3. Review executable parts when confirmation is needed. If you decline, sync leaves the configuration and installations as they are.
4. After approval, save any edited manifest first, then any changed lock.
5. Build and install plugins for each agent, then record what was installed. Check changed installs and record a successful run.
6. If installation fails after sync saves the inputs, run `ks sync` again.

## Commands and their steps

| Command | Manifest | Lock | Agents |
| --- | --- | --- | --- |
| `ks add`, `ks remove` | edits | rewrites | reconciles |
| `ks lock` | reads | rewrites if the result changes | untouched |
| `ks update` | reads | rewrites | reconciles |
| `ks sync` | reads | rewrites if it is missing or stale | reconciles |
| `ks sync --locked` | reads | never writes | reconciles |
| `ks list`, `ks tree`, and `ks why` | reads | reads | untouched, no network |
