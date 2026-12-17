<!-- diataxis: how-to -->

# Try your changes before you publish

Use a marketplace checkout to test your plugin in Claude Code and Codex. Start
in the project where you want to use the plugin. This example assumes the
marketplace checkout is in the sibling folder `../skills`.

1. Add the checkout to the project's [`ks.toml`](manifest.md#marketplaces).

   ```toml
   [marketplaces]
   work = { path = "../skills" }
   ```

2. Install from it and review any hooks or MCP servers it asks to run.

   ```sh
   ks add roadmap --marketplace work
   ```

   The prompt shows which folder you are trusting. In this recording,
   `<scratch>` stands for the absolute path to the temporary directory.

   ```text
   roadmap (untagged), for Claude Code and Codex:
     from the folder <scratch>/skills (declared as ../skills)
     1. hook: session_start (hooks/hooks.json) runs `sh "${PLUGIN_ROOT}/demo.sh"`
       new
       does not say what it may do: assume it can read and write anything and reach any server
     2. MCP server: demo-mcp runs `sh -c "exit 0"` / runs `sh -c "exit 0"` with cwd `.`
       new
       does not say what it may do: assume it can read and write anything and reach any server
   Enter s to skip selected hooks or MCP servers.
   Install these? [y/N/s] y
   ```

   Run `ks why roadmap` to see both paths again when the checkout is outside the
   project.

3. Edit the plugin in the checkout, then run `ks sync` and restart the agents.
   The checkout is never watched. Changed hooks and MCP servers ask for approval
   again on the next sync.

4. From the marketplace checkout, run `ks check` before you push. If it reports
   stale catalog files, run `ks marketplace build` and check again.
   See the [authoring guide](authoring.md#check-your-work).

5. To switch back, replace the folder entry with the marketplace's
   [Git repository URL](manifest.md#marketplaces) and run `ks sync` from the
   project. Review the hooks and MCP servers again. The approvals from the
   folder checkout do not carry over to the Git source.

## Troubleshooting

- **The marketplace folder `../skills` does not exist.** Check out the
  marketplace at that path or remove the entry from the `ks.toml` named in the error.
- **Git-ignored files will be installed.** Folder installs include ignored
  files inside plugins. Run `ks sync -v` to see up to 20 paths when changes are
  about to be installed. Move files such as `.env` out of the plugin tree.
- **`ks.lock` is out of date.** On another machine, check that the marketplace
  catalog and files match the original checkout, or run `ks lock` to accept
  the differences.
- **Release refused because it uses local dependencies.** Replace the local
  marketplace or out-of-package path dependency with a Git source, or remove
  the dependency before releasing.
