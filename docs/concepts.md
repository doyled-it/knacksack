<!-- diataxis: explanation -->

# How knacksack works

knacksack separates three things: what you ask for, what was resolved, and what is installed. Each has its own file or folder, and each command moves one step along the line.

## The manifest says what you want

`ks.toml` lists the packages a project or a user wants, with a version requirement and sometimes a source. You edit it by hand or with `ks add` and `ks remove`. A package you author uses the same file format, so a single `ks.toml` can describe both what a folder is and what it needs. See [ks.toml](manifest.md).

## The lock says what was chosen

`ks.lock` records every package that was resolved, including the ones your packages depend on. For each it records the source, the version, the commit and a checksum of the files. The lock is written by `ks` and is meant to be committed, so that everyone installs the same bytes. See [ks.lock](lock.md).

A package is identified by where it comes from, not by the marketplace it was listed in. Two marketplaces that point at the same repository and folder offer the same package. Two different sources that share a name are an error that names both. [Dependency resolution](resolution.md) has the details.

## The agents are told what to load

Claude Code and Codex each load plugins in their own way. `ks` builds a plugin folder for each agent from the same files and registers it where that agent looks: a generated marketplace for Claude Code, and the Codex command line for Codex. `ks` records which entries it created and edits only those, so settings you wrote yourself stay untouched.

Because the lock holds a checksum of each package's files, `ks` can check that what is on disk is what was locked, and `ks sync` can reconcile the installation with the lock without asking the network anything.

## Code that runs needs your say-so

A skill is text. A hook or an MCP server is a program that an agent starts. So `ks` treats them differently: before the first install of a hook or MCP server on a machine it shows the program and what its publisher says it needs, and waits for you. The lock records what you approved. If a later version changes a hook, or a file that a hook could run, `ks update` asks again for the parts it affects, and does not ask when only skills or text changed. The publisher's declaration of powers is information for you, and `ks` does not enforce it.

## Commands and their steps

| Command | Manifest | Lock | Agents |
| --- | --- | --- | --- |
| `ks add`, `ks remove` | edits | rewrites | reconciles |
| `ks lock` | reads | rewrites if the result changes | untouched |
| `ks update` | reads | rewrites | reconciles |
| `ks sync` | reads | rewrites if it is missing or stale | reconciles |
| `ks sync --locked` | reads | never writes | reconciles |
| `ks list`, `ks tree`, `ks why` | reads | reads | untouched, no network |
