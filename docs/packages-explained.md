<!-- diataxis: explanation -->

# Skills, plugins and marketplaces

A skill gives an agent a workflow. A plugin bundles components for installation. A marketplace tells an installer where to find plugins.

![A marketplace lists plugins, and a plugin can contain skills and executable parts. Description follows.](diagrams/package-types.svg)

1. A **marketplace** lists plugins and their source locations. A listing can point to a folder in the marketplace or a separate repository.
2. A **plugin** can bundle skills, Markdown commands and agent definitions, command hooks, and MCP servers. Command hooks and local MCP servers can start programs.
3. A **skill** is a folder with `SKILL.md`. The agent loads the instructions when relevant. Skills can also ship scripts the instructions ask the agent to run.

| What it is | What marks it | Can it run code | Example |
| --- | --- | --- | --- |
| **Skill:** task instructions | `SKILL.md` | The agent can invoke bundled scripts | `ks add review --path ./review` |
| **Plugin:** installable bundle | `plugin.json` in the agent's plugin directory | Command hooks and local servers can start programs | `ks add tools --git https://example.org/tools.git` |
| **Marketplace:** catalog of plugin sources | `marketplace.json` in the paths shown above | The catalog is data | `ks add tools --marketplace team` |

Claude Code loads bundled agent definitions. knacksack skips Codex plugins that contain only agent definitions and packaging files. The two agents also differ in which hooks and servers they load.

In `ks.toml`, standalone skills and plugins are package dependencies. Marketplace aliases such as `team` provide sources for those dependencies. knacksack wraps a standalone skill in a plugin for installation and generates an agent-specific manifest.

knacksack asks for confirmation when executable parts need approval. On supported systems it sandboxes eligible commands with publisher-declared powers. See [how the sandbox works](sandbox.md) or [how to author packages](authoring.md).
