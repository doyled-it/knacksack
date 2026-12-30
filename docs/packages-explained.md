<!-- diataxis: explanation -->

# Skills, plugins, and marketplaces

Skills give agents instructions, plugins bundle components, and marketplaces list plugins.

![A marketplace lists three plugins. Workflow chains its skills and depends on Review.](diagrams/package-types.svg)

1. The **marketplace** lists Workflow, Review, and Notes. Each listing can point to a folder in the marketplace or a separate repository.
2. In **Workflow**, an entry skill starts the chain from brainstorm to plan to build to finish. Its optional command hooks and local MCP server need `ks` approval.
3. **Review** and **Notes** each contain one skill. Workflow depends on Review, which people can also install on its own.

- A plugin can also bundle commands, agent definitions, and monitors.
- A skill is a folder with `SKILL.md`, which the agent loads when relevant. The agent can invoke scripts bundled with the skill.

| What it is | What marks it | Can it run code |
| --- | --- | --- |
| **Skill** | `SKILL.md` | Bundled scripts, frontmatter hooks, and Claude Code shell commands |
| **Plugin** | Optional `.claude-plugin/plugin.json`, or a Codex compatibility manifest at `.codex-plugin/plugin.json` | Command hooks, local MCP and LSP servers, monitors, modules, and command settings |
| **Marketplace** | `.claude-plugin/marketplace.json` or `.agents/plugins/marketplace.json` | The catalog is data |

knacksack does not read a root `plugin.json`. It still finds hook and MCP files in their default locations.

To add a local skill, a Git plugin, or a marketplace plugin:

```console
$ ks add review --path ./review
$ ks add tools --git https://example.org/tools.git
$ ks add tools --marketplace team=https://example.org/market.git
```

The last command adds `tools` from the marketplace. `ks.toml` keeps the name `team` for that marketplace.

## How to split your work

- **Skill.** Give each skill one job, a clear name, and a description of when to use it. Agents read the full instructions only when they select a skill.
- **Handoff.** Write a skill for each decision point and name the next skill at the handoff.
- **Plugin.** Group skills that share a purpose and change together.
- **Sequence.** Use an entry skill to pick the first skill, and let each skill name the next. [Superpowers](https://github.com/obra/superpowers) hands off from brainstorming to planning, execution, and finishing.
- **Executable parts.** Put hooks and MCP servers in the plugin that needs them.
- **Trust review.** Plugins with no hooks, servers, or other reviewed parts install without `ks` trust review. Skill shell commands [fall outside review](#what-knacksack-reviews).
- **Marketplace.** Use one catalog per publisher or team to list multiple plugins.

| Signal | Do this |
| --- | --- |
| People always use the skills together | Put them in one plugin. |
| Someone wants one without the other | Use separate plugins. |
| Only one skill needs a hook or MCP server | Consider a separate plugin. |
| One plugin builds on another | Use separate plugins with a dependency. |
| A skill has grown past one job | Split it into skills that hand off. |

- Avoid a separate plugin for every skill people always use together.
- Avoid one large plugin full of unrelated skills.

To declare what a plugin depends on:

- `ks` installs [dependencies declared in any of these places](resolution.md#transitive-requirements).
  - The plugin's [`ks.toml`](manifest.md#dependencies).
  - Either agent's `plugin.json` in the location listed above.
  - The plugin's marketplace entry.
- Claude Code resolves dependencies on native installs, subject to marketplace rules. It ignores `ks.toml`.
- When installing from a local marketplace in Codex, install each required plugin separately.

## How the agents differ

- **Claude Code.** Skills and commands can run frontmatter hooks. Claude Code loads plugin agent definitions but ignores their frontmatter hooks.
- **Codex.** Plugin commands become skills, and plugin `agents/` is ignored. Codex skips LSP servers, monitors, modules, command settings, and hooks in skill and command frontmatter.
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
