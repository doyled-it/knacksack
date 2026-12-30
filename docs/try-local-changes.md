<!-- diataxis: how-to -->

# Try your changes before you publish

Test your plugin in both agents. Start in the project that uses it, with the marketplace checkout in `../skills`.

1. Register the checkout in the project's [manifest](manifest.md#marketplaces):

   ```toml
   [marketplaces]
   work = { path = "../skills" }
   ```

2. Install from the checkout:

   ```console
   $ ks add roadmap --marketplace work
   ```

   - [Review hooks and MCP servers](manage-packages.md#confirm-executable-parts).
   - The review shows the declared and resolved paths.
   - **Checkout is outside the project.** Run `ks why roadmap` to see both paths later.

3. Edit the plugin and sync from the project:

   ```console
   $ ks sync
   ```

   - Restart the agents.
   - Sync picks up edits without watching the checkout.
   - **Hooks or MCP servers changed.** Review them again.

4. Run the check in the checkout folder before pushing:

   ```console
   $ ks check
   ```

   - **Stale catalogs.** [Rebuild them](authoring.md#build-the-marketplace-catalogs), then check again.

5. After you push, switch back to Git. Replace the folder entry with the [Git repository URL](manifest.md#marketplaces):

   ```toml
   [marketplaces]
   work = "https://example.org/team/skills.git"
   ```

6. Sync from the project:

   ```console
   $ ks sync
   ```

   Review executable parts again because folder approvals do not transfer.

<a id="troubleshooting"></a>

## Fix local checkout problems

| Problem | Action |
| --- | --- |
| Missing checkout | Clone to `../skills` or remove the entry from the manifest named in the error. |
| Git-ignored files | Folder installs include ignored files inside plugins. Sync warns once per marketplace when it installs them. Use `-v` for up to 20 paths. Move files such as `.env` outside the plugin. |
| Git-ignored file scan fails | The sync warning includes a bounded, sanitized excerpt of Git stderr when available, with credentials redacted. |
| Stale lock on another machine | Match the original catalog and files, or accept changes with `ks lock`. |
| Release refuses local dependencies | Replace the local marketplace or out-of-package path with Git, or remove the dependency. |
