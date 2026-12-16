<!-- diataxis: reference -->

# Native revisions and the removal gate

Recorded on macOS with `ADOPT_PINS_ONLY=1 sh proof/adopt-doctor.sh target/debug/ks`.
The fixture repository had no tags. Both agents ran under the same scratch
home, shown as `<scratch>` below.

The dry run showed the installed versions and proposed marketplace
declarations. The cache copy of `untagged` matched the source tip.

```text
untagged@adopt-pins   Codex, user scope, 1.0.0
    from    https://example.test/adopt-pins (plugins/untagged)
    adds    untagged = { marketplace = "adopt-pins", agents = ["codex"] }
```

The validator reported only the reserved-name error. The proof checked the
managed setting immediately before invoking the native uninstall command.

```text
note: Claude Code rejects the name claude-adopt-fixture for a plugin outside its own marketplace; ks checked the rest of the manifest and the plugin files
note: Reinstall journal: <scratch>/adopt-state/adopt-journal.jsonl
Adopted 2 packages
Removed 2 native copies
Managed copy enabled before removal
```

`ks lock -g --locked` exited 0. Each package had the fixture's exact commit
in the lock. The startup probe loaded the managed skill and agent, and its
SessionStart hook exited 0. The session stopped at the model call.

```text
Resolved 2 packages in 2.27s
commit = "506d076e1c6e8e8260c2d0922a6121d72b4d3d87"
commit = "506d076e1c6e8e8260c2d0922a6121d72b4d3d87"
session result: terminal_reason=api_error
plugins: [('claude-adopt-fixture@ks-global', '1.0.0')]
skills: ['claude-adopt-fixture:claude-adopt-fixture']
agents: ['claude-adopt-fixture:claude-adopt-fixture']
hook events: ['SessionStart -> success (exit 0)']
--- agent config in the real home, before and after (expect identical) ---
identical
```

The comparison recorded SHA-256 hashes or absence for
`.claude/settings.json`, `.claude/settings.local.json`,
`.claude/plugins/installed_plugins.json`, `.claude/plugins/known_marketplaces.json`,
`.codex/config.toml` with its `[projects.*]` tables excluded,
`.codex/hooks.json`, and `.agents/plugins/marketplace.json`. It also compared
entry counts under `.claude/plugins`, `.codex/plugins`, and `.agents`,
with `.in_use`, `synced`, and `store` subtrees excluded. The separate
timestamp scan listed synchronized skill metadata and keychain files without
identifying what wrote them.
