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

![A project using knacksack, from repository files to agent installations. Description follows.](diagrams/project.svg)

1. `ks` resolves the requirements in `ks.toml` and records the choices in `ks.lock`.
2. The lock identifies each source and tree checksum. `ks` fetches the chosen trees as needed and checks them against the lock.
3. `ks` builds per-agent plugin folders in its state directory, applies exclusions and wraps eligible commands. Claude Code uses a generated directory marketplace and project-local enablement. Codex installs through its CLI. Ownership records identify the entries `ks` manages.

## Code that runs needs your say-so

Before installing an executable part that needs approval on this machine,
`ks` shows what the agent runs or loads and what the publisher says it needs. That includes plugin hooks, hooks in skill or command frontmatter,
MCP servers, language servers, modules, monitors and command settings.
The lock records which parts you approved. If a newer version changes
a part's definition, its declared powers or code it could run, `ks update`
asks for a new approval. The publisher's declaration tells you what it
claims the part needs. On macOS and Linux, `ks` runs the commands it
can wrap inside a sandbox built from that declaration. See the
[confirmation guide](manage-packages.md#confirm-executable-parts) and
[how knacksack sandboxes plugin commands](sandbox.md).

## What `ks sync` does

![What ks sync does, from checking the lock to recording a successful sync. Description follows.](diagrams/sync.svg)

1. Check the stamp and current installations. If the audit passes, return without fetching or running an agent process.
2. Reuse a valid lock or resolve it, fetch missing trees, verify checksums and plan for each agent. Probe the launcher if the plan needs new wrappers.
3. Review executable parts when confirmation is needed. Declining stops apply. When approved, save any edited manifest first, followed by any changed lock.
4. Build per-agent folders, apply changes and record ownership. Verify changed installs and stamp a successful run. If apply fails after saving the inputs, run `ks sync` to retry.

## Commands and their steps

| Command | Manifest | Lock | Agents |
| --- | --- | --- | --- |
| `ks add`, `ks remove` | edits | rewrites | reconciles |
| `ks lock` | reads | rewrites if the result changes | untouched |
| `ks update` | reads | rewrites | reconciles |
| `ks sync` | reads | rewrites if it is missing or stale | reconciles |
| `ks sync --locked` | reads | never writes | reconciles |
| `ks list`, `ks tree`, `ks why` | reads | reads | untouched, no network |
