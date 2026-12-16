<!-- diataxis: landing -->

# knacksack

knacksack is a package manager for agent skills and plugins. Its command is `ks`. It installs, updates and removes skills and plugins for Claude Code and Codex, resolves what they depend on, and records exactly what is installed in a lock file. If you write skills, the same tool scaffolds, checks, versions and releases them.

knacksack is in early development and has not had a release. The pages say where something is not available yet.

## Start here

- [Tutorial: install a skill from a folder](getting-started.md) takes ten minutes.
- [Install knacksack](install.md) says what works today.
- Using `claude plugin` or `codex plugin` already? [Migrate](migrate.md).

## Guides

- [Add, update and remove packages](manage-packages.md)
- [Author a skill, plugin or marketplace](authoring.md)
- [Try your changes before you publish](try-local-changes.md)

## Reference

- [Commands](commands.md), [ks.toml](manifest.md), [environment and exit codes](environment.md) and [planned work](planned.md)
- Formats: [ks.lock](lock.md), [tree checksum](checksum.md), [executable parts](executable-parts.md) and [registry index](registry-index.md)

## Background

- [How knacksack works](concepts.md)
- [Dependency resolution](resolution.md)

knacksack is licensed under the GNU Affero General Public License v3.0 or later. The source is at [github.com/doyled-it/knacksack](https://github.com/doyled-it/knacksack).
