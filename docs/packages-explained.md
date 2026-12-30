<!-- diataxis: explanation -->

# Skills, plugins and marketplaces

![How marketplaces, plugins and skills fit together](diagrams/package-types.svg)

1. A **marketplace** lists plugins and their sources. A listing can point to a folder in the marketplace or a separate repository.
2. A **plugin** can bundle skills, commands and agent definitions. It can also bundle hooks, servers and monitors.
3. A **skill** is a folder with `SKILL.md`, which the agent loads when relevant. The agent can invoke scripts bundled with a skill.

| What it is | What marks it | Can it run code |
| --- | --- | --- |
| **Skill** | `SKILL.md` | Bundled scripts, frontmatter hooks and Claude Code shell commands |
| **Plugin** | Optional `plugin.json` in `.claude-plugin/`, or a Codex compatibility manifest in `.codex-plugin/` | Command hooks, local MCP and LSP servers, monitors, modules and command settings |
| **Marketplace** | `.claude-plugin/marketplace.json` or `.agents/plugins/marketplace.json` | The catalog is data |

knacksack does not read a root `plugin.json`. It still finds hook and MCP files in their default locations.

To add a local skill, a Git plugin or a marketplace plugin:

```console
$ ks add review --path ./review
$ ks add tools --git https://example.org/tools.git
$ ks add tools --marketplace team=https://example.org/market.git
```

The last command adds `tools` from the marketplace. `ks.toml` keeps the name `team` for that marketplace.

## How the agents differ

- **Claude Code.** Skills and commands can run frontmatter hooks. Claude Code loads plugin agent definitions but ignores their frontmatter hooks.
- **Codex.** Plugin commands become skills, and plugin `agents/` is ignored. Codex skips LSP servers, monitors, modules, command settings and hooks in skill and command frontmatter.
- **Project-scope MCP.** Codex skips MCP servers from project plugins.
- **Agent-only plugins.** knacksack skips these on Codex when they contain only agent definitions and packaging files.

## What knacksack reviews

knacksack packages standalone skills as plugins for installation and generates a manifest for each agent.

knacksack asks for confirmation when executable parts, including supported Markdown hooks, need approval.

Claude Code can run inline `` !`command` `` and fenced ```` ```! ```` blocks when it loads a skill or command.

For executable review, knacksack reads only hooks in Markdown frontmatter. Shell commands in the body fall outside its review and sandbox.

knacksack does not review or sandbox scripts the agent runs because a skill tells it to.

On supported systems, knacksack sandboxes plugin commands it can wrap. The sandbox limits them to the access the publisher lists.

See [how the sandbox works](sandbox.md) and [how to author packages](authoring.md).
