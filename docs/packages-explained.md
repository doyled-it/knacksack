<!-- diataxis: explanation -->

# Skills, plugins and marketplaces

A skill gives an agent a workflow. A plugin bundles components, and a marketplace tells an installer where to find plugins.

![How marketplaces, plugins and skills fit together](diagrams/package-types.svg)

1. A **marketplace** lists plugins and their sources. A listing can point to a folder in the marketplace or a separate repository.
2. A **plugin** can bundle skills, commands and agent definitions. It can also bundle hooks, servers and monitors.
3. A **skill** is a folder with `SKILL.md`, which the agent loads when relevant. The agent can invoke scripts bundled with a skill.

| What it is | What marks it | Can it run code |
| --- | --- | --- |
| **Skill** | `SKILL.md` | Bundled scripts, frontmatter hooks and Claude Code shell commands |
| **Plugin** | Optional `plugin.json` in `.claude-plugin/`, or a Codex compatibility manifest in `.codex-plugin/` | Command hooks, local MCP and LSP servers, and monitors can start programs |
| **Marketplace** | `.claude-plugin/marketplace.json` or `.agents/plugins/marketplace.json` | The catalog is data |

These examples add a local skill, a plugin from Git and a plugin from a marketplace.

```console
$ ks add review --path ./review
$ ks add tools --git https://example.org/tools.git
$ ks add tools --marketplace team=https://example.org/market.git
```

The last command declares `team` and adds the `tools` plugin from it. In `ks.toml`, marketplace aliases provide sources for package dependencies.

## How the agents differ

- **Claude Code.** Claude Code loads bundled agent definitions. Skills, commands and agent definitions can contain hooks in their Markdown frontmatter.
- **Codex.** Codex turns plugin commands into skills. It ignores plugin `agents/` and skips MCP servers from project-scope plugins.
- **Agent-only plugins.** knacksack skips these on Codex when they contain only agent definitions and packaging files.

## What knacksack reviews

knacksack packages standalone skills as plugins for installation and generates a manifest for each agent.

knacksack asks for confirmation when executable parts, including supported Markdown hooks, need approval.

Claude Code runs shell commands written as `` !`command` `` when a skill loads. knacksack does not review or sandbox those commands.

On supported systems, the sandbox limits eligible commands to the access the publisher lists. See [how the sandbox works](sandbox.md) and [how to author packages](authoring.md).
