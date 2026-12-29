<!-- diataxis: how-to -->

# Migrate from claude plugin and codex plugin

Preview adoption in the project. For user-scope plugins, including Codex native installs, use `-g`.

```sh
ks adopt --dry-run
ks adopt -g --dry-run
```

Review each plugin's marketplace, dependency and version. Rerun without `--dry-run` to adopt. Use [manual migration](#move-one-plugin-to-ks-manually) for blocked plugins or a different source. See [removal checks and the reinstall journal](doctor-adopt.md#ks-adopt).

## Equivalent commands

Each entry shows what you ran and what to run with `ks`.

### Install a plugin

Use a marketplace name to install the same plugin with `ks`.

```sh
# Native commands
claude plugin install <plugin>@<marketplace>
codex plugin add <plugin>@<marketplace>

ks add <plugin> --marketplace <marketplace>
```

Declare the marketplace in `ks.toml` unless it is the built-in `claude-plugins-official`. For ambiguous names, specify `--git`, `--registry` or `--path`.

### Add a marketplace

You ran:

```sh
claude plugin marketplace add <source>
codex plugin marketplace add <source>
```

Add an entry to `[marketplaces]` in `ks.toml`. A string is a Git repository. A table with `url` is an HTTPS marketplace manifest. See [ks.toml](manifest.md#marketplaces).

```toml
[marketplaces]
work = "https://example.org/skills.git"
```

For a checkout on disk, see [Try your changes before you publish](try-local-changes.md).

### Update a plugin

Use `ks outdated` to check available versions, then update the plugin.

```sh
# Native command
claude plugin update <plugin>

ks update <plugin>
```

### Uninstall a plugin

Remove the plugin installed by `ks`.

```sh
# Native commands
claude plugin uninstall <plugin>
codex plugin remove <plugin>@<marketplace>

ks remove <plugin>
```

### See what is installed

Show locked packages and their status in each agent.

```sh
# Native commands
claude plugin list
codex plugin list

ks list
```

Use the native commands to see plugins installed outside `ks`.

`ks add` installs for every agent that is present. Use `--agent claude` or `--agent codex` to install for one.

## Move one plugin to ks manually

If the adoption preview shows that you need to migrate manually, find the plugin's native key.

```sh
claude plugin list
codex plugin list
```

Then, for each plugin you want to move:

1. Install it with `ks`, from the same source. For a plugin from a Git repository:

   ```sh
   ks add example-tools --git https://example.org/team/tools.git --subdir plugins/example-tools
   ```

   If the plugin has executable parts that need confirmation, `ks` shows them in one prompt. See [confirm executable parts](manage-packages.md#confirm-executable-parts).

2. Check that `ks` installed it.

   ```sh
   ks list
   ```

   The plugin should show `installed` for each agent you use.

3. Restart the agent, as the warnings `ks` printed say, and check the plugin loads.

4. Remove the agent's own copy. Until this step both copies are installed, so do it soon after you have checked the `ks` copy.

   ```sh
   claude plugin uninstall example-tools --keep-data
   codex plugin remove example-tools@<marketplace>
   ```

   Use the plugin name exactly as `claude plugin list` or `codex plugin list` shows it. `codex plugin remove` also accepts the marketplace as `--marketplace <marketplace>`. `claude plugin uninstall` removes the user-scope install by default. If you installed the plugin for a project or locally, add `--scope project` or `--scope local`.

5. Commit `ks.toml` and `ks.lock` so the rest of your team gets the same installation with `ks sync`.

## Things that differ

- A plugin that has hooks in two files is skipped for Codex, and `ks` says so in its message.
- Codex does not start MCP servers from project plugins. When a project install includes one, `ks` warns once and prints the `ks add -g` command that gives the server to Codex.
- Versions come from Git tags (`1.2.3` or `v1.2.3`, or `<name>--v1.2.3` for a plugin in a subfolder). A package without tags is `untagged` and follows a commit. See [dependency resolution](resolution.md#versions-and-pins).
