<!-- diataxis: how-to -->

# Migrate from claude plugin and codex plugin

Preview adoption in the project. For user-scope plugins, including Codex native installs, use `-g`.

```console
$ ks adopt --dry-run
$ ks adopt -g --dry-run
```

Review marketplace, dependency and version, then rerun without `--dry-run`. Use manual migration for blockers or a different source. See [verification and the reinstall journal](doctor-adopt.md#ks-adopt).

## Equivalent commands

| Native command | With knacksack |
| --- | --- |
| <a id="install-a-plugin"></a>`claude plugin install <plugin>@<marketplace>`, `codex plugin add <plugin>@<marketplace>` | `ks add <plugin> --marketplace <marketplace>` |
| <a id="add-a-marketplace"></a>`claude plugin marketplace add <source>`, `codex plugin marketplace add <source>` | Add the source to [`[marketplaces]`](manifest.md#marketplaces). |
| <a id="update-a-plugin"></a>`claude plugin update <plugin>` | `ks update <plugin>` (`ks outdated` previews availability). |
| <a id="uninstall-a-plugin"></a>`claude plugin uninstall <plugin>`, `codex plugin remove <plugin>@<marketplace>` | `ks remove <plugin>` for managed copies. |
| <a id="see-what-is-installed"></a>`claude plugin list`, `codex plugin list` | `ks list` for locked packages and agent status. Use native lists for other installs. |

Declare the marketplace unless it's built-in `claude-plugins-official`. Disambiguate with `--git`, `--registry` or `--path`. Add targets every present agent by default. Use `--agent claude` or `--agent codex` to pick one.

## Move one plugin to ks manually

Use the exact native key from `claude plugin list` or `codex plugin list`.

1. Install from the same source and [review executable parts](manage-packages.md#confirm-executable-parts).

   ```console
   $ ks add example-tools --git https://example.org/team/tools.git --subdir plugins/example-tools
   $ ks list
   ```

2. Check for `installed`, restart the agent as prompted, then verify the plugin loads.
3. Remove the native copy promptly to avoid duplicate installs.

   ```console
   $ claude plugin uninstall example-tools --keep-data
   $ codex plugin remove example-tools@<marketplace>
   ```

   Claude Code defaults to user scope. Add `--scope project` or `--scope local` as needed. Codex also accepts `--marketplace <marketplace>`.

4. Commit `ks.toml` and `ks.lock` so teammates can run `ks sync`.

## Things that differ

- `ks` skips and reports Codex plugins with hooks in multiple files.
- Codex skips project MCP servers. `ks` warns once and prints the `ks add -g` command.
- [Git tags determine versions](resolution.md#versions-and-pins). Tagless packages are `untagged` and follow a commit.
