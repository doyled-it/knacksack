<!-- diataxis: how-to -->

# Try your changes before you publish

Test a plugin in both agents from a marketplace checkout. Start in the consuming project with the checkout in `../skills`.

1. Register `../skills` in the project's [manifest](manifest.md#marketplaces):

   ```toml
   [marketplaces]
   work = { path = "../skills" }
   ```

2. Install and [review hooks and MCP servers](manage-packages.md#confirm-executable-parts).

   ```console
   $ ks add roadmap --marketplace work
   ```

   Review shows both declared and resolved paths. For external checkouts, `ks why roadmap` shows both again.

3. Edit the plugin, run `ks sync` and restart the agents. Sync picks up edits without watching the checkout, and asks again for changed hooks and MCP servers.

4. Run `ks check` in the checkout before pushing. [Rebuild stale catalogs](authoring.md#build-the-marketplace-catalogs) and recheck.

5. To switch back, replace the path with the [Git URL](manifest.md#marketplaces) and sync from the project. Review parts again. Folder approvals do not transfer.

## Troubleshooting

| Problem | Action |
| --- | --- |
| Missing checkout | Clone to `../skills` or remove the entry from the manifest named in the error. |
| Git-ignored files | Folder installs include ignored files inside plugins. Sync warns once per marketplace when installing them. Use `-v` for up to 20 paths. Move files such as `.env` outside the plugin. |
| Git-ignored file scan fails | The sync warning includes a bounded, sanitized excerpt of Git stderr when available, with credentials redacted. |
| Stale lock on another machine | Match the original catalog and files, or accept changes with `ks lock`. |
| Release refuses local dependencies | Replace the local marketplace or out-of-package path with Git, or remove the dependency. |
