<!-- diataxis: reference -->
# Codex hook command forms

## What was run

[`proof/codex-hook-forms.sh`](../../proof/codex-hook-forms.sh) installed a local
fixture with 12 hook commands on Codex 0.170.0. It listed the hooks through
`hooks/list`, added the two trust hashes that the listing reported, and ran
two turns against the loopback model fixture. The second turn inherited
`CLAUDE_PLUGIN_ROOT=/evil/claude` and `PLUGIN_ROOT=/evil/plugin`. Each run used
a scratch home and the configuration hashes from the real home matched.

## Reported commands and runtime values

`<cache>` stands for `<scratch>/.codex/plugins/cache/ks-forms/forms/1.0.0`.
`<data>` stands for `<scratch>/.codex/plugins/data/forms-ks-forms`.
“Both roots” means `CLAUDE_PLUGIN_ROOT` and `PLUGIN_ROOT` both contained
`<cache>` in each turn. `CODEX_PLUGIN_ROOT` was unset and the working directory
was `<scratch>/work` for every successful invocation.

| Form | `hooks/list` command | Hook log from both turns |
| --- | --- | --- |
| Braced `PLUGIN_ROOT` | `"<cache>/bin/h.sh" plugin-root-only` | Ran, both roots |
| Braced `CLAUDE_PLUGIN_ROOT` | `"<cache>/bin/h.sh" claude-root-only` | Ran, both roots |
| `${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}` | `"${CLAUDE_PLUGIN_ROOT:-<cache>}/bin/h.sh" combined` | Ran, both roots |
| `${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}` | `"${PLUGIN_ROOT:-<cache>}/bin/h.sh" combined-reversed` | Ran, both roots |
| Repeated root | `"<cache>/bin/h.sh" twice "<cache>"` | Ran, both roots |
| Mixed roots | `"<cache>/bin/h.sh" mixed "<cache>"` | Ran, both roots |
| Single quotes | `'<cache>/bin/h.sh' single-quoted` | Ran, both roots |
| Token adjacent to a closing quote | `"<cache>"/bin/h.sh adjacent` | Ran, both roots |
| `$PLUGIN_ROOT` | `"$PLUGIN_ROOT/bin/h.sh" dollar-plugin-root` | Ran, both roots |
| `$CLAUDE_PLUGIN_ROOT` | `"$CLAUDE_PLUGIN_ROOT/bin/h.sh" dollar-claude-root` | Ran, both roots |
| Literal default | `"${CLAUDE_PLUGIN_ROOT:-/nonexistent}/bin/h.sh" other-default` | Ran, both roots |
| `${CLAUDE_PLUGIN_DATA}` | `"<data>/bin/h.sh" data-var \|\| echo data-var-failed >> "$PROOF_HOOK_LOG"` | `data-var-failed` |

## What `ks` approves

`ks` checks the exact reported command against the verified cache path for the
first ten rows. The literal default and the data directory expression remain
unsupported. The fixture explicitly trusted them in the runtime probe to
record their behavior independently of `ks`.

The baseline at `64d36ab` and the updated release build each installed the
same fixture in a separate scratch home. On the baseline, the hook listing
after `ks sync -g --trust` showed six trusted hooks. The bare
`${CLAUDE_PLUGIN_ROOT}` command, both root-to-root fallbacks, and the mixed
command were among the untrusted entries. `ks doctor -g` exited 1. An excerpt
shows the old diagnostic shape.

```text
error: Codex does not match what ks installed
  cause: hook "hooks/hooks.json:session_start:0:1" in "forms" cannot be approved
         help: use the direct ${PLUGIN_ROOT} form in the hook command and run ks
         lock
  help: `ks doctor -g -v`
```

After `ks sync -g --trust` on the updated build, the listing showed all ten
supported hooks as trusted. The literal default and the data expression were
still untrusted. Sync printed one note for the two unsupported commands.
Doctor printed the same note and exited 0.

```text
Global scope
note: 2 hooks in forms cannot run on Codex (they use unsupported variable substitutions); -v lists them
  help: use ${PLUGIN_ROOT} or ${CLAUDE_PLUGIN_ROOT} for the plugin folder in the
        hook command, then run ks lock
```

Current wording says that ks did not approve the hooks for Codex and keeps
the count and the `-v` hint.

```text
No problems found
doctor exit: 0
```

Re-run the probe with a release build and an optional baseline binary.

```sh
cargo build --release --locked
KS_AFTER="$PWD/target/release/ks" sh proof/codex-hook-forms.sh
```

Set `KS_BEFORE` to the absolute path to the baseline executable to include the
before run.
