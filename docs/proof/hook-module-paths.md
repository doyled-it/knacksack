# Hook module path resolution

<!-- diataxis: reference -->

## Observed runtime behavior

The probe ran version 2.1.349 from a scratch working directory through
`agent` in `proof/lib.sh`. The helper printed `HOME=<scratch>` before
each invocation. Each fixture had two files with distinct markers and
one `modules` entry. The custom fixture named
`./config/extra.json` in its plugin manifest.

```sh
agent claude --version
agent claude --plugin-dir "$SCRATCH/$fixture" \
  --debug-file "$SCRATCH/$fixture.debug" -p hello \
  --output-format stream-json --verbose --include-hook-events </dev/null
```

The file-writing probe left all three mark files absent. The loader
reported the selected paths when it refused the `node:fs` imports.
A second probe threw a distinctive error from each module's exported
`register` function. The debug log recorded the marker after the loader
called `register`.

| Fixture | Hooks file | Entry | File selected | Observed marker |
| --- | --- | --- | --- | --- |
| Standard | `hooks/hooks.json` | `./live/m.js` | `hooks/live/m.js` | `MODULE_MARK_hooks` |
| Custom | `config/extra.json` | `./live/m.js` | `config/live/m.js` | `MODULE_MARK_config` |
| Parent | `hooks/hooks.json` | `../live/m.js` | `live/m.js` | `MODULE_MARK_parent` |

All three print-mode runs exited 1 with `Not logged in · Please run /login`
after the debug log recorded the marker. No credentials were supplied.
`home_check` reported matching real-home agent configuration hashes and
plugin directory counts.

## Inferred cases

Only the three rows above were observed in the runtime. For other forms,
`ks` accepts plain relative names, repeated separators, and `.` segments
using its path normalization and package lookup rules. It refuses any
`$`, `~`, or `%` in a module entry, any trailing slash, and any `..`
after a named segment. It also refuses paths that escape the plugin.

## Released plugin dry run

The cached copy of `claude-security` 0.13.1 has
`"modules": ["./live/register.js"]` in `hooks/hooks.json` and ships the
file at `hooks/live/register.js`. The scratch copy added a minimal
`ks.toml` with the released name and version so `ks check` could inspect
the package. The project used a local path dependency on that copy.
The three commands used scratch home, config, state, and cache directories.
The agent executable was a stub that returned the version. No plugin code ran.
`home_check` reported matching real-home agent configuration hashes and
plugin directory counts.

```text
$ ks lock
HOME=<scratch>
Locked 1 package in 2.77s
[exit 0]
$ (cd claude-security && ks check)
HOME=<scratch>
warning: Powers for module `hooks/live/register.js` are undeclared. It is treated as able to read and write anything.
[other diagnostics omitted]
Checked 1 plugin in 4.08s
  10 warnings
[exit 0]
$ ks sync --dry-run --agent claude
HOME=<scratch>
[plan lines omitted]
Parts that run code and need your confirmation
claude-security (untagged), for Claude Code:
[hook entries omitted]
  module: hooks/live/register.js loads code into Claude Code
    new
    does not say what it may do: assume it can read and write anything and reach any server
[exit 0]
```
