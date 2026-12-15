<!-- diataxis: reference -->

# Planned commands

These commands are in the command list and in `ks --help`, but they do nothing yet. Each one prints an error that begins ``error: `ks <command>` is not implemented yet``, adds a `cause:` and a `help:` line, and exits with code 3. This page lists what each is meant to do and what to use today. It will change as they are built.

## ks init

Create a package manifest. Until it exists, `ks add` creates a `ks.toml` when a project has none, and `ks new` creates a manifest for a skill, plugin or marketplace you author. The format is on the [ks.toml page](manifest.md).

## ks doctor

Report duplicate copies of a package, marketplaces that have gone stale, and installs that knacksack does not manage, with the command that fixes each. Until it exists, `ks list` shows what knacksack installed, and `claude plugin list` and `codex plugin list` show what the agents have.

## ks adopt

Bring packages you installed with the agents' own commands under knacksack's management, without installing them again by hand. It is meant to show a dry run first, then for each package install knacksack's copy, check that the agent loads it, and only then remove the agent's own copy. Until it exists, follow the manual steps in [migrate from claude plugin and codex plugin](migrate.md).

## ks cache clean

Delete cached package data. The cache folder is safe to delete by hand: knacksack fetches again when it needs a tree. Do not delete the state folder, which holds the marketplaces that Claude Code loads plugins from. The [environment page](environment.md#folders) says which is which.

## ks completions

Generate shell completions for a shell you name. There is no workaround.

## Powers and the confirmation prompt

The prompt that [`ks add`, `ks update` and `ks sync`](manage-packages.md#confirm-hooks-and-mcp-servers) show before installing a hook or an MCP server works today. It lists each part and the powers its publisher declared, and it says those declarations are set by the publisher and not enforced. The wording of that prompt and the power declarations in `ks.toml` may still change before the first release.
