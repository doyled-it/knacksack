<!-- diataxis: explanation -->

# How knacksack works

`ks.toml` declares what you want. `ks` writes the source, version, commit and file checksum of every resolved package, including transitive dependencies. Commit [`ks.lock`](lock.md) so others install the same bytes.

Source and folder identify a package across marketplaces. If two distinct sources share a name, resolution fails and names both. See [dependency resolution](resolution.md).

## The agents are told what to load

Claude Code and Codex each load plugins in their own way. `ks` builds a plugin folder for each agent from the same files and registers it where that agent looks: a generated marketplace for Claude Code, and the Codex command line for Codex. `ks` records which entries it created and edits only those, so settings you wrote yourself stay untouched.

Because the lock holds a checksum of each package's files, `ks` can check that what is on disk is what was locked, and `ks sync` can reconcile the installation with the lock without asking the network anything.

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

## Commands and their steps

| Command | Manifest | Lock | Agents |
| --- | --- | --- | --- |
| `ks add`, `ks remove` | edits | rewrites | reconciles |
| `ks lock` | reads | rewrites if the result changes | untouched |
| `ks update` | reads | rewrites | reconciles |
| `ks sync` | reads | rewrites if it is missing or stale | reconciles |
| `ks sync --locked` | reads | never writes | reconciles |
| `ks list`, `ks tree`, `ks why` | reads | reads | untouched, no network |
