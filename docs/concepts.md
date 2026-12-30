<!-- diataxis: explanation -->

# How knacksack works

`ks.toml` declares requirements. Commit [`ks.lock`](lock.md), which records sources, versions, commits and file checksums for the full dependency graph, so others install the same bytes.

Source and folder identify a package across marketplaces. If two distinct sources share a name, resolution fails and names both. See [dependency resolution](resolution.md).

## The agents are told what to load

`ks` builds both agents' plugin folders from the same files. It registers a generated marketplace for Claude Code and uses the CLI for Codex. Ownership records limit edits to managed entries.

Tree checksums let `ks sync` reconcile the installed files against the lock offline.

## Code that runs needs your say-so

When approval is needed, `ks` shows what each agent runs or loads and what the publisher declares. The lock records approvals. Updates ask again for definition, powers or runnable code changes. See [review and reapproval](manage-packages.md#confirm-executable-parts) and [sandbox eligibility on macOS and Linux](sandbox.md).

## Commands and their steps

| Command | Manifest | Lock | Agents |
| --- | --- | --- | --- |
| `ks add`, `ks remove` | edits | rewrites | reconciles |
| `ks lock` | reads | rewrites if the result changes | untouched |
| `ks update` | reads | rewrites | reconciles |
| `ks sync` | reads | rewrites if it is missing or stale | reconciles |
| `ks sync --locked` | reads | never writes | reconciles |
| `ks list`, `ks tree`, `ks why` | reads | reads | untouched, no network |
