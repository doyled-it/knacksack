<!-- diataxis: how-to -->

# Migrate from claude plugin and codex plugin

Preview native adoption in the current project:

```console
$ ks adopt --dry-run
```

Preview user-scope adoption, including Codex native installs:

```console
$ ks adopt -g --dry-run
```

- Check the marketplace, dependency and version in the preview.
- Rerun without `--dry-run` to adopt.
- **Blocker or different source.** [Move the plugin manually](#move-one-plugin-to-ks-manually).
- `ks adopt` removes native copies after verification.
- See [verification and the reinstall journal](doctor-adopt.md#ks-adopt).

<a id="equivalent-commands"></a>

## Replace native commands

| Native command | With knacksack |
| --- | --- |
| <a id="install-a-plugin"></a>`claude plugin install <plugin>@<marketplace>` | `ks add <plugin> --marketplace <marketplace>` |
| `codex plugin add <plugin>@<marketplace>` | `ks add <plugin> --marketplace <marketplace>` |
| <a id="add-a-marketplace"></a>`claude plugin marketplace add <source>` | Declare the source in [`[marketplaces]`](manifest.md#marketplaces). |
| `codex plugin marketplace add <source>` | Declare the source in [`[marketplaces]`](manifest.md#marketplaces). |
| <a id="update-a-plugin"></a>`claude plugin update <plugin>` | `ks update <plugin>`. Use `ks outdated` to check availability. |
| <a id="uninstall-a-plugin"></a>`claude plugin uninstall <plugin>` | `ks remove <plugin>` for a managed copy. |
| `codex plugin remove <plugin>@<marketplace>` | `ks remove <plugin>` for a managed copy. |
| <a id="see-what-is-installed"></a>`claude plugin list` | `ks list` for locked packages and agent status. |
| `codex plugin list` | `ks list` for locked packages and agent status. |

- Use native lists for installs outside knacksack.
- Declare the marketplace first, unless it is the built-in `claude-plugins-official`.
- Disambiguate with [`--git`, `--registry` or `--path`](commands.md#ks-add).
- `ks add` targets all present agents.
- **One agent only.** Pass `--agent claude` or `--agent codex`.

## Move one plugin to ks manually

1. Find the exact key for the native copy:

   ```console
   $ claude plugin list
   $ codex plugin list
   ```

2. Install from the same source:

   ```console
   $ ks add example-tools --git https://example.org/team/tools.git --subdir plugins/example-tools
   $ ks list
   ```

   - [Review executable parts](manage-packages.md#confirm-executable-parts).
   - Check for `installed` in the package list.
   - Restart the agent as prompted and verify the plugin loads.

3. Remove the native copy promptly to avoid duplicates:

   ```console
   $ claude plugin uninstall example-tools@<marketplace> --keep-data
   $ codex plugin remove example-tools@<marketplace>
   ```

   | Native option | Effect |
   | --- | --- |
   | Claude Code `--scope user` | Remove a user install. This is the default. |
   | Claude Code `--scope project` | Remove a project install. |
   | Claude Code `--scope local` | Remove a local install. |
   | Codex `--marketplace <marketplace>` | Pass the marketplace separately from the name. |

4. Commit `ks.toml` and `ks.lock` so teammates can run `ks sync`.

<a id="things-that-differ"></a>

## Check migration limits

- **Codex plugin has hooks in multiple files.** `ks` skips and reports it.
- **Project MCP server for Codex.** Codex skips it, so `ks` warns once and prints the `ks add -g` command.
- **No Git tag.** The package is `untagged` and follows a commit.
- See [Git version selection](resolution.md#versions-and-pins).
