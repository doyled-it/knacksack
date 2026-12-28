# Progress on terminal stderr

See [the sync reference](../sync.md#executable-part-approvals) for the current trust review and picker.

The macOS release binary ran `ks lock` and `ks sync` with one local dependency under a scratch home. The fixture held the scope lock for 2.8 seconds after the first progress frame so both commands had time to show the elapsed counter. Stderr used a pseudo-terminal and stdout used a separate pipe.

```sh
cargo build --release --locked
sh proof/progress.sh
```

Times are seconds since the command was launched. Each `<erase>` marks a carriage return and erase-line sequence. The capture renders the ANSI styling as plain text.

```text
HOME=<scratch>
$ ks lock -g
 0.05s stderr  <erase> Locking dependencies  0.0s
 0.30s stderr  <erase> Waiting for scope  0.2s
 0.56s stderr  <erase> Waiting for scope  0.5s
 0.81s stderr  <erase> Waiting for scope  0.7s
 1.07s stderr  <erase> Waiting for scope  1.0s
 1.32s stderr  <erase> Waiting for scope  1.2s
 1.57s stderr  <erase> Waiting for scope  1.5s
 1.83s stderr  <erase> Waiting for scope  1.7s
 2.08s stderr  <erase> Waiting for scope  2.0s
 2.34s stderr  <erase> Waiting for scope  2.2s
 2.59s stderr  <erase> Waiting for scope  2.5s
 2.84s stderr  <erase> Waiting for scope  2.7s
 2.94s stderr  <erase> Resolved 1 package in 2.89s
 2.95s stderr  Locked 1 package in 2.89s
 2.95s stderr   + roadmap
$ ks sync -g
 0.06s stderr  <erase> Checking scope  0.0s
 0.31s stderr  <erase> Waiting for scope  0.2s
 0.56s stderr  <erase> Waiting for scope  0.5s
 0.82s stderr  <erase> Waiting for scope  0.7s
 1.07s stderr  <erase> Waiting for scope  1.0s
 1.32s stderr  <erase> Waiting for scope  1.2s
 1.57s stderr  <erase> Waiting for scope  1.5s
 1.83s stderr  <erase> Waiting for scope  1.7s
 2.08s stderr  <erase> Waiting for scope  2.0s
 2.34s stderr  <erase> Waiting for scope  2.2s
 2.59s stderr  <erase> Waiting for scope  2.5s
 2.84s stderr  <erase> Waiting for scope  2.7s
 2.96s stderr  <erase> Resolved 1 package in 0ms
 2.96s stderr  note: no supported agent found
```

The next lock used `TERM=dumb`. Progress appeared on its own lines. The quiet run produced no output, and the JSON run printed only its document.

```text
$ ks lock -g
 0.02s stderr  Locking dependencies  0.0s
 0.02s stderr  Waiting for scope  0.0s
 0.02s stderr  Checking the lock  0.0s
 0.02s stderr  Resolved 1 package in 1ms
```

The real-home agent configuration snapshot matched before and after the run.

## Terminal width and trust prompt

The release proof limits progress to 17 printable columns with `COLUMNS=18`, breaks a manifest to show an error, then declines an install from a terminal. A UTF-8 terminal takes the answer as one key, so a cursor-up and erase sequence replaces the question with the answered line.

```text
Restrict progress to 17 columns with COLUMNS=18
$ ks lock -g
 0.01s stderr  <erase> Locking dep  0.0s
 0.02s stderr  <erase> Resolved 1 package in 2ms
$ ks lock -g --quiet
$ ks lock -g --json
$ ks lock -g
 0.01s stderr  <erase> Locking dependencies  0.0s
 0.01s stderr  <erase> error: invalid ks.toml manifest
 0.01s stderr    cause: ks.toml: invalid TOML manifest: TOML error at line 1, column 9: key
 0.01s stderr           with no value, expected `=`
 0.01s stderr    help: correct the indicated value or key in ks.toml
Decline a trust prompt
$ ks sync -g
 0.04s stderr  <erase> Checking scope  0.0s
 0.30s stderr  <erase> Waiting for scope  0.2s
 0.54s stderr  <erase> Preparing packages roadmap (1 of 1)  0.5s
 0.55s stderr  <erase> Source
 0.55s stderr  roadmap (untagged)   new source
 0.55s stderr    from path+pkg. You have not installed anything from it before.
 0.55s stderr    for Claude Code
 0.55s stderr  What it can do
 0.55s stderr  Runs code on your computer, as you, every time, without asking.
 0.55s stderr  It can read your files, your conversation and your environment, and use your
 0.55s stderr  network. What each script can do to the agent:
 0.55s stderr    echo fixture  1 hook
 0.55s stderr      runs at session start, can add hidden text Claude reads, and make later
 0.55s stderr        shell commands start with code it chooses
 0.55s stderr    For all capabilities, events and arguments, run again with -v.
 0.55s stderr  What the code does
 0.55s stderr  Not declared. The publisher does not say, and ks does not limit it.
 0.55s stderr  ks cannot verify this code.
 0.55s stderr    ks found none of these in the code it read.
 0.56s stderr  ? Let roadmap run this code?
 0.56s stderr    y  yes, install everything
 0.56s stderr    n  no, install nothing (default, same as Enter)
 0.56s stderr  <cursor up 3, erase below>✔ Let roadmap run this code? · no
 0.56s stderr  error: installation declined
 0.56s stderr    help: leave a part out with `without = [...]` in ks.toml
PASS: timed redraws, clean output boundaries, trust prompt, plain terminal, quiet and JSON
```
