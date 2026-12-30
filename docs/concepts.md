<!-- diataxis: explanation -->

# How knacksack works

`ks.toml` declares requirements. Commit [`ks.lock`](lock.md), which records sources, versions, commits and file checksums for the full dependency graph, so others install the same bytes.

Source and folder identify a package across marketplaces. If two distinct sources share a name, resolution fails and names both. See [dependency resolution](resolution.md).

## The agents are told what to load

`ks` builds both agents' plugin folders from the same files. It registers a generated marketplace for Claude Code and uses the CLI for Codex. Ownership records limit edits to managed entries.

Tree checksums let `ks sync` reconcile the installed files against the lock offline.

![A project using knacksack](diagrams/project.svg)

1. `ks` resolves the requirements in `ks.toml` and records the choices in `ks.lock`.
2. The lock identifies each source and tree checksum. `ks` fetches the chosen trees as needed and checks them against the lock.
3. `ks` builds plugin folders for each agent in its state directory. It leaves out excluded parts and sandboxes eligible commands.
4. Claude Code uses a generated directory marketplace and project-local settings. Codex installs through its CLI.
5. `ks` records what it installed.

## Code that runs needs your say-so

When approval is needed, `ks` shows what each agent runs or loads and what the publisher declares. The lock records approvals. Updates ask again for definition, powers or runnable code changes. See [review and reapproval](manage-packages.md#confirm-executable-parts) and [sandbox eligibility on macOS and Linux](sandbox.md).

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
| `ks list`, `ks tree`, `ks why` | reads | reads | untouched, no network |
