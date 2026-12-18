# Progress on terminal stderr

This historical transcript records earlier prompt wording. See [the sync reference](../sync.md#executable-part-approvals) for the current trust review and picker.

The macOS release binary ran `ks lock` and `ks sync` with one local dependency under a scratch home. The fixture held the scope lock for 2.8 seconds after the first progress frame so both commands had time to show the elapsed counter. Stderr used a pseudo-terminal and stdout used a separate pipe.

```sh
cargo build --release --locked
sh proof/progress.sh
```

Times are seconds since the command was launched. Each `<erase>` marks a carriage return and erase-line sequence. The capture renders the ANSI styling as plain text.

```text
$ ks lock -g
 1.57s stderr  <erase>   Locking dependencies  0s
 1.83s stderr  <erase>   Waiting for scope  0s
 2.59s stderr  <erase>   Waiting for scope  1s
 3.60s stderr  <erase>   Waiting for scope  2s
 4.40s stderr  <erase>   Checking the lock  2s
 4.41s stderr  <erase> Locked 1 package in 2.84s
$ ks sync -g
 0.01s stderr  <erase>   Checking scope  0s
 0.27s stderr  <erase>   Waiting for scope  0s
 1.02s stderr  <erase>   Waiting for scope  1s
 2.04s stderr  <erase>   Waiting for scope  2s
 2.84s stderr  <erase>   Checking agents  2s
 2.89s stderr  <erase> Resolved 1 package in 2.88s
 2.89s stderr  note: no supported agent found
```

The next lock used `TERM=dumb`. Progress appeared on its own lines. The quiet run produced no output, and the JSON run produced one document on stdout with empty stderr. The final run used an invalid manifest and cleared progress before printing the diagnostic.

```text
$ ks lock -g
 0.01s stderr    Locking dependencies  0s
 0.01s stderr    Waiting for scope  0s
 0.01s stderr    Checking the lock  0s
 0.01s stderr  Resolved 1 package in 1ms
$ ks lock -g --quiet
$ ks lock -g --json
$ ks lock -g
 0.01s stderr  <erase>   Locking dependencies  0s
 0.02s stderr  <erase> error: invalid ks.toml manifest
 0.02s stderr    cause: ks.toml: invalid TOML manifest: TOML error at line 1, column 9: key
 0.02s stderr           with no value, expected `=`
 0.02s stderr    help: correct the indicated value or key in ks.toml
PASS: timed redraws, clean output boundaries, plain terminal, quiet and JSON
```

The real-home agent configuration snapshot matched before and after the run.

## Terminal width and trust prompt

The release proof limits progress to 17 printable columns with `COLUMNS=18` and declines an install from a terminal. These excerpts show the erase before the status and the trust prompt after its package details. Ctrl-C leaves the last progress line on screen.

```text
Restrict progress to 17 columns with COLUMNS=18
$ ks lock -g
 0.01s stderr  <erase>   Locking dep  0s
 0.01s stderr  <erase> Resolved 1 package in 2ms
Decline a trust prompt
$ ks sync -g
 0.01s stderr  <erase>   Checking scope  0s
 0.27s stderr  <erase>   Waiting for scope  0s
 0.52s stderr  <erase>   Preparing packages  1 of 1  roadmap  claude --version  0s
 [package details omitted]
 0.54s stderr  Install these? [y/N/s] n
 0.54s stderr  error: installation declined
 0.54s stderr    help: leave a part out with `without = [...]` in ks.toml
PASS: timed redraws, clean output boundaries, trust prompt, plain terminal, quiet and JSON
```
