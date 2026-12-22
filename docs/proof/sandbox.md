# Sandbox launch transcript

<!-- diataxis: reference -->

Latency recording on macOS started at a one-minute load of 41.43 after waiting ten minutes for a load of 8 or lower.

## Darwin arm64, uid 501, real

```text
25.6.0
$ <repo>/target/release/ks --version
HOME=<scratch>
knacksack 0.1.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Darwin direct launch

```text
$ <repo>/target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjUwNzE5IiwgImxvY2FsaG9zdDo1MDcyMSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvb3B0L2hvbWVicmV3L2Jpbi9ub2RlIiwgIi9vcHQvaG9tZWJyZXcvYmluL3B5dGhvbjMiLCAiL3Vzci9iaW4vY3VybCIsICIvdXNyL2Jpbi9naXQiXX0 --part proof:direct --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /opt/homebrew/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["ALL_PROXY", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "NODE_USE_ENV_PROXY", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. proof:direct does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above."}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: declared direct launch
$ <repo>/target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFtdLCAid3JpdGUiOiBbXX0sICJuZXQiOiBbXSwgImVudiI6IFtdLCAiZXhlYyI6IFtdfQ --part proof:empty --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /opt/homebrew/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "error 1: Operation not permitted", "undeclared_read": "error 1: Operation not permitted", "declared_write": "error 1: Operation not permitted", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "error 1: Operation not permitted", "undeclared_exec_file_read": "error 1: Operation not permitted", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "error 1: Operation not permitted", "env_declared": "", "env_undeclared": "", "env_names": ["HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING"], "declared_net": "error 1: Operation not permitted", "undeclared_net": "error 1: Operation not permitted", "tcp_direct": "error 1: Operation not permitted", "https": "error 1: Operation not permitted"}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: empty direct launch
CHECK PASS: declared read and write
CHECK PASS: undeclared read, write and program denied
CHECK PASS: declared program ran
CHECK PASS: undeclared program file was readable
CHECK PASS: declared environment only
CHECK PASS: empty table denied fixture reads, writes and TCP
CHECK PASS: declared host responded
CHECK PASS: undeclared host: proxy denial on Darwin, reachable on Linux
$ <repo>/target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjUwNzE5IiwgImxvY2FsaG9zdDo1MDcyMSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvb3B0L2hvbWVicmV3L2Jpbi9ub2RlIiwgIi9vcHQvaG9tZWJyZXcvYmluL3B5dGhvbjMiLCAiL3Vzci9iaW4vY3VybCIsICIvdXNyL2Jpbi9naXQiXX0 --part proof:https --plugin-dir <scratch>/fixture/market/plugins/proofkit -- curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:50721/
HOME=<scratch>
curl: (77) error setting certificate verify locations:  CAfile: <scratch>/fixture/fixture.crt CApath: none
[exit 77] [real-home audit: agent config hashes and plugin directory counts match]
$ curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:50721/
HOME=<scratch>
fixture reached
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ <repo>/target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjUwNzE5IiwgImxvY2FsaG9zdDo1MDcyMSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvb3B0L2hvbWVicmV3L2Jpbi9ub2RlIiwgIi9vcHQvaG9tZWJyZXcvYmluL3B5dGhvbjMiLCAiL3Vzci9iaW4vY3VybCIsICIvdXNyL2Jpbi9naXQiXX0 --part proof:native-ca --plugin-dir <scratch>/fixture/market/plugins/proofkit -- curl -sS --max-time 5 --ca-native https://localhost:50721/
HOME=<scratch>
curl: (60) SSL certificate problem: self signed certificate
More details here: https://curl.se/docs/sslcerts.html
curl failed to verify the legitimacy of the server and therefore could not
establish a secure connection to it. To learn more about this situation and
how to fix it, please visit the web page mentioned above.
[exit 60] [real-home audit: agent config hashes and plugin directory counts match]
The local server uses a self-signed certificate. This does not establish whether curl opened the keychain.
$ <repo>/target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFtdLCAid3JpdGUiOiBbXX0sICJuZXQiOiBbXSwgImVudiI6IFtdLCAiZXhlYyI6IFtdfQ --part proof:keychain --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /usr/bin/security find-certificate -c 'ISRG Root X1' /System/Library/Keychains/SystemRootCertificates.keychain
HOME=<scratch>
keychain: "/System/Library/Keychains/SystemRootCertificates.keychain"
version: 256
class: 0x80001000
attributes:
    "alis"<blob>="ISRG Root X1"
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ /usr/bin/security find-certificate -c 'ISRG Root X1' /System/Library/Keychains/SystemRootCertificates.keychain
HOME=<scratch>
keychain: "/System/Library/Keychains/SystemRootCertificates.keychain"
version: 256
class: 0x80001000
attributes:
    "alis"<blob>="ISRG Root X1"
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Darwin load probe and sync (real)

```text
$ claude --version
HOME=<scratch>
2.1.353 (Claude Code)
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ codex --version
HOME=<scratch>
codex-cli 0.170.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ sandbox-exec -p '(version 1)(allow default)' <repo>/target/release/ks -g sync --trust
HOME=<scratch>
Resolved 1 package in 15ms
Installed 1 package in 11.32s
 + proofkit (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync -g` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment

1 note (agent definitions and hooks Codex cannot use). -v shows them.
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /opt/homebrew/bin/node
claude: proof-python as authored: /opt/homebrew/bin/python3
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
codex: proof-node as authored: /opt/homebrew/bin/node
codex: proof-python as authored: /opt/homebrew/bin/python3
$ /opt/homebrew/bin/python3 -I <repo>/proof/pty-answer.py y <repo>/target/release/ks -g sync
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.2s
Source
proofkit (untagged)   new source
  from
    path+<scratch>/fixture/market/plugins/proofkit,
    through
    path+<scratch>/fixture/market.
    You have not installed anything from it before.
  from the folder <scratch>/fixture/market (declared as <scratch>/fixture/market)
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
    1 hook
    On Claude Code:
      can rewrite, block or approve Claude's actions before they run, without
        asking you
    On Codex:
      can rewrite or block Codex's actions before they run
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher declares nothing.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py"
    undeclared
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  proof-node  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `/opt/homebrew/bin/node ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-node.cjs` /
      runs `/opt/homebrew/bin/node ./bin/sandbox-node.cjs` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  proof-python  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs
      `/opt/homebrew/bin/python3 ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py mcp`
      / runs `/opt/homebrew/bin/python3 ./bin/sandbox-part.py mcp` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 6 parts declares nothing:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session`,
  `proof-node`, `proof-python`
  ks holds it to this on this computer.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`
  starts: `/opt/homebrew/bin/python3` hooks/hooks.json:1
  ks could not follow 1 place: 1 file it did not read
`proof-node`
  starts: `/opt/homebrew/bin/node` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read
`proof-python`
  starts: `/opt/homebrew/bin/python3` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read

? Let proofkit run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let proofkit run this code? yes
Applying  1.1s
Applying codex (2 of 2)  6.1s
Applying codex (2 of 2)  11.2s
Resolved 1 package in 46ms
Installed 1 package in 11.42s
 + proofkit (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

1 note (agent definitions and hooks Codex cannot use). -v shows them.
[exit 0]
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: sync with plain review
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
codex: proof-node wrapped via <scratch>/state/bin/ks
codex: proof-python wrapped via <scratch>/state/bin/ks
$ <repo>/target/release/ks -g info --local proofkit
HOME=<scratch>
Source
proofkit (untagged)   matches ks.lock
  from
    path+<scratch>/fixture/market/plugins/proofkit,
    through
    path+<scratch>/fixture/market
  from the folder <scratch>/fixture/market (declared as <scratch>/fixture/market)
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
    1 hook
    On Claude Code:
      can rewrite, block or approve Claude's actions before they run, without
        asking you
    On Codex:
      can rewrite or block Codex's actions before they run
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher declares nothing.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py"
    undeclared
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  proof-node  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `/opt/homebrew/bin/node ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-node.cjs` /
      runs `/opt/homebrew/bin/node ./bin/sandbox-node.cjs` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  proof-python  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs
      `/opt/homebrew/bin/python3 ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py mcp`
      / runs `/opt/homebrew/bin/python3 ./bin/sandbox-part.py mcp` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 6 parts declares nothing:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session`,
  `proof-node`, `proof-python`
  ks holds it to this on this computer.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`
  starts: `/opt/homebrew/bin/python3` hooks/hooks.json:1
  ks could not follow 1 place: 1 file it did not read
`proof-node`
  starts: `/opt/homebrew/bin/node` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read
`proof-python`
  starts: `/opt/homebrew/bin/python3` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ <repo>/target/release/ks -g why proofkit
HOME=<scratch>
proofkit (direct requirement in ks.toml)
  marketplace folder: <scratch>/fixture/market (<scratch>/fixture/market)
  hook: pre_tool_use (hooks/hooks.json)
    runs `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
    ks holds it to this on this computer.
  hook: session_start (hooks/hooks.json)
    runs `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
    ks holds it to this on this computer.
  hook: session_start (hooks/hooks.json)
    runs `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty`
    The publisher declares nothing.
    ks holds it to this on this computer.
  hook: session_start (hooks/hooks.json)
    runs `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared`
    Not declared. The publisher does not say, and ks does not limit it.
  MCP server: proof-node
    runs `/opt/homebrew/bin/node ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-node.cjs` / runs `/opt/homebrew/bin/node ./bin/sandbox-node.cjs` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
    ks holds it to this on this computer.
  MCP server: proof-python
    runs `/opt/homebrew/bin/python3 ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py mcp` / runs `/opt/homebrew/bin/python3 ./bin/sandbox-part.py mcp` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
    ks holds it to this on this computer.
  ks cannot verify this code.
  `hook: pre_tool_use (hooks/hooks.json)`,
    `hook: session_start (hooks/hooks.json)`
    starts: `/opt/homebrew/bin/python3` hooks/hooks.json:1
    ks could not follow 1 place: 1 file it did not read
  `MCP server: proof-node`
    starts: `/opt/homebrew/bin/node` .codex-mcp.json:1
    ks could not follow 3 places: 1 working directory outside the package, 2
      files it did not read
  `MCP server: proof-python`
    starts: `/opt/homebrew/bin/python3` .codex-mcp.json:1
    ks could not follow 3 places: 1 working directory outside the package, 2
      files it did not read
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ <repo>/target/release/ks -g info --local proofkit --json
HOME=<scratch>
{"id": "hooks/hooks.json:pre_tool_use:0:0", "kind": "hook", "sandbox": {"mode": "enforced", "not_enforced": [], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:0", "kind": "hook", "sandbox": {"mode": "enforced", "not_enforced": [], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:1", "kind": "hook", "sandbox": {"mode": "enforced", "not_enforced": [], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:2", "kind": "hook", "sandbox": {"mode": "unsandboxed", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_table"}}
{"id": "proof-node", "kind": "mcp", "sandbox": {"mode": "enforced", "not_enforced": [], "reason": null}}
{"id": "proof-python", "kind": "mcp", "sandbox": {"mode": "enforced", "not_enforced": [], "reason": null}}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Darwin wrapped hooks and MCP turns

```text
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude hook turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "ALL_PROXY", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "NODE_USE_ENV_PROXY", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:pre_tool_use:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "ALL_PROXY", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "NODE_USE_ENV_PROXY", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:session_start:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 1: Operation not permitted", "undeclared_read": "error 1: Operation not permitted", "declared_write": "error 1: Operation not permitted", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "error 1: Operation not permitted", "undeclared_exec_file_read": "error 1: Operation not permitted", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "error 1: Operation not permitted", "env_declared": "", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING"], "declared_net": "error 1: Operation not permitted", "undeclared_net": "error 1: Operation not permitted", "tcp_direct": "error 1: Operation not permitted", "https": "error 1: Operation not permitted", "stdin_event": "SessionStart"}
declared writes: mcp-node, pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: SessionStart and PreToolUse used declared powers
CHECK PASS: empty table denied the read and TCP connection
CHECK PASS: no table ran as authored
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:52085/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin...
tool: /bin/zsh -lc 'printf sandbox-tool-ran' in_progress None
tool: /bin/zsh -lc 'printf sandbox-tool-ran' completed 0 sandbox-tool-ran
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex hook turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["ALL_PROXY", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "LOGNAME", "NODE_USE_ENV_PROXY", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:pre_tool_use:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["ALL_PROXY", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "LOGNAME", "NODE_USE_ENV_PROXY", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:session_start:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 1: Operation not permitted", "undeclared_read": "error 1: Operation not permitted", "declared_write": "error 1: Operation not permitted", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "error 1: Operation not permitted", "undeclared_exec_file_read": "error 1: Operation not permitted", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "error 1: Operation not permitted", "env_declared": "", "env_undeclared": "", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "LC_CTYPE", "LOGNAME", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING"], "declared_net": "error 1: Operation not permitted", "undeclared_net": "error 1: Operation not permitted", "tcp_direct": "error 1: Operation not permitted", "https": "error 1: Operation not permitted", "stdin_event": "SessionStart"}
declared writes: pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: SessionStart and PreToolUse used declared powers
CHECK PASS: empty table denied the read and TCP connection
CHECK PASS: no table ran as authored
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: mcp__plugin_proofkit_proof-python__check_powers
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: [{"type": "text", "text": "{\"run\": \"mcp-python\", \"declared_read\": \"ok: declared marker\", \"undeclared_read\": \"error 1: Operation not permitted\", \"declared_write\": \"ok: 8\", \"undeclared_write\": \"error 1: Operation not permitted\", \"declared_exec\": \"exit 0: git version 2.54.0 (Apple Git-157)\", \"undeclared_exec_file_read\": \"ok: #!/bin/sh\", \"undeclared_exec\": \"error 1: Operation not permitted\", \"python3\": \"exit 0: python ready\", \"node\": \"exit 0: node ready\", \"env_declared\": \"fixture-present\", \"env_undeclared\": \"\", \"env_names\": [\"AI_AGENT\", \"ALL_PROXY\", \"CLAUDECODE\", \"CLAUDE_CODE_ENTRYPOINT\", \"CLAUDE_CODE_SESSION_ID\", \"CLAUDE_PLUGIN_DATA\", \"CLAUDE_PLUGIN_ROOT\", \"CLAUDE_PROJECT_DIR\", \"HOME\", \"HTTPS_PROXY\", \"HTTP_PROXY\", \"LC_CTYPE\", \"NODE_USE_ENV_PROXY\", \"PATH\", \"PROOF_PRESENT\", \"PWD\", \"TMPDIR\", \"__CF_USER_TEXT_ENCODING\", \"all_proxy\", \"http_proxy\", \"https_proxy\"], \"declared_net\": \"exit 0: fixture reached\", \"undeclared_net\": \"exit 0: knacksack: blocked connection to 127.0.0.1:50719. proof-python does not declare this host in net.\", \"tcp_direct\": \"error 1: Operation not permitted\", \"https\": \"exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\"}"}]
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude python turn completed
declared writes: mcp-python, pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: python MCP tool wrote its declared marker
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
tool requested: mcp__plugin_proofkit_proof-node__check_powers
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: [{"type": "text", "text": "{\"run\":\"mcp-node\",\"declared_read\":\"ok: declared marker\",\"undeclared_read\":\"error 1: Operation not permitted\",\"declared_write\":\"ok: 8\",\"undeclared_write\":\"error 1: Operation not permitted\",\"declared_exec\":\"exit 0: git version 2.54.0 (Apple Git-157)\",\"undeclared_exec_file_read\":\"ok: #!/bin/sh\",\"undeclared_exec\":\"error 1: Operation not permitted\",\"python3\":\"exit 0: python ready\",\"node\":\"exit 0: node ready\",\"env_declared\":\"fixture-present\",\"env_undeclared\":\"\",\"env_names\":[\"AI_AGENT\",\"ALL_PROXY\",\"CLAUDECODE\",\"CLAUDE_CODE_ENTRYPOINT\",\"CLAUDE_CODE_SESSION_ID\",\"CLAUDE_PLUGIN_DATA\",\"CLAUDE_PLUGIN_ROOT\",\"CLAUDE_PROJECT_DIR\",\"HOME\",\"HTTPS_PROXY\",\"HTTP_PROXY\",\"LC_CTYPE\",\"NODE_USE_ENV_PROXY\",\"PATH\",\"PROOF_PRESENT\",\"PWD\",\"TMPDIR\",\"__CF_USER_TEXT_ENCODING\",\"all_proxy\",\"http_proxy\",\"https_proxy\"],\"declared_net\":\"exit 0: fixture reached\",\"undeclared_net\":\"exit 0: knacksack: blocked connection to 127.0.0.1:50719. proof-node does not declare this host in net.\",\"tcp_direct\":\"error 1: Operation not permitted\",\"https\":\"exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\",\"node_env_names\":[\"AI_AGENT\",\"ALL_PROXY\",\"CLAUDECODE\",\"CLAUDE_CODE_ENTRYPOINT\",\"CLAUDE_CODE_SESSION_ID\",\"CLAUDE_PLUGIN_DATA\",\"CLAUDE_PLUGIN_ROOT\",\"CLAUDE_PROJECT_DIR\",\"HOME\",\"HTTPS_PROXY\",\"HTTP_PROXY\",\"NODE_USE_ENV_PROXY\",\"PATH\",\"PROOF_PRESENT\",\"PWD\",\"TMPDIR\",\"__CF_USER_TEXT_ENCODING\",\"all_proxy\",\"http_proxy\",\"https_proxy\"]}"}]
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude node turn completed
declared writes: mcp-node, pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: node MCP tool wrote its declared marker
$ /opt/homebrew/bin/python3 -I <repo>/proof/codex_rpc.py <scratch>/work '[["hooks/list",{"cwds":["$cwd"]}],["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-python","threadId":"$thread","tool":"check_powers","arguments":{}}],["mcpServer/tool/call",{"server":"proof-node","threadId":"$thread","tool":"check_powers","arguments":{}}]]'
HOME=<scratch>
hooks/list: [{"key": "proofkit@ks-global:hooks/hooks.json:pre_tool_use:0:0", "eventName": "preToolUse", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:0", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:1", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:2", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}]
mcpServerStatus/list [["proof-node", ["check_powers"], null], ["proof-python", ["check_powers"], null]]
mcpServer/tool/call {"content": [{"type": "text", "text": "{\"run\": \"mcp-python\", \"declared_read\": \"ok: declared marker\", \"undeclared_read\": \"error 1: Operation not permitted\", \"declared_write\": \"ok: 8\", \"undeclared_write\": \"error 1: Operation not permitted\", \"declared_exec\": \"exit 0: git version 2.54.0 (Apple Git-157)\", \"undeclared_exec_file_read\": \"ok: #!/bin/sh\", \"undeclared_exec\": \"error 1: Operation not permitted\", \"python3\": \"exit 0: python ready\", \"node\": \"exit 0: node ready\", \"env_declared\": \"\", \"env_undeclared\": \"\", \"env_names\": [\"ALL_PROXY\", \"HOME\", \"HTTPS_PROXY\", \"HTTP_PROXY\", \"LC_CTYPE\", \"NODE_USE_ENV_PROXY\", \"PATH\", \"TMPDIR\", \"__CF_USER_TEXT_ENCODING\", \"all_proxy\", \"http_proxy\", \"https_proxy\"], \"declared_net\": \"exit 0: fixture reached\", \"undeclared_net\": \"exit 0: knacksack: blocked connection to 127.0.0.1:50719. proof-python does not declare this host in net.\", \"tcp_direct\": \"error 1: Operation not permitted\", \"https\": \"exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\"}"}]}
mcpServer/tool/call {"content": [{"type": "text", "text": "{\"run\":\"mcp-node\",\"declared_read\":\"ok: declared marker\",\"undeclared_read\":\"error 1: Operation not permitted\",\"declared_write\":\"ok: 8\",\"undeclared_write\":\"error 1: Operation not permitted\",\"declared_exec\":\"exit 0: git version 2.54.0 (Apple Git-157)\",\"undeclared_exec_file_read\":\"ok: #!/bin/sh\",\"undeclared_exec\":\"error 1: Operation not permitted\",\"python3\":\"exit 0: python ready\",\"node\":\"exit 0: node ready\",\"env_declared\":\"\",\"env_undeclared\":\"\",\"env_names\":[\"ALL_PROXY\",\"HOME\",\"HTTPS_PROXY\",\"HTTP_PROXY\",\"LC_CTYPE\",\"NODE_USE_ENV_PROXY\",\"PATH\",\"TMPDIR\",\"__CF_USER_TEXT_ENCODING\",\"all_proxy\",\"http_proxy\",\"https_proxy\"],\"declared_net\":\"exit 0: fixture reached\",\"undeclared_net\":\"exit 0: knacksack: blocked connection to 127.0.0.1:50719. proof-node does not declare this host in net.\",\"tcp_direct\":\"error 1: Operation not permitted\",\"https\":\"exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\",\"node_env_names\":[\"ALL_PROXY\",\"HOME\",\"HTTPS_PROXY\",\"HTTP_PROXY\",\"NODE_USE_ENV_PROXY\",\"PATH\",\"TMPDIR\",\"__CF_USER_TEXT_ENCODING\",\"all_proxy\",\"http_proxy\",\"https_proxy\"]}"}]}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
declared writes: mcp-node, mcp-python
undeclared writes: none
CHECK PASS: both MCP tools wrote their declared markers
```

## Darwin missing launcher, doctor and recovery

```text
$ /bin/sh -c '"$1" exec --blocking' fixture <scratch>/state/bin/ks
HOME=<scratch>
fixture: <scratch>/state/bin/ks: No such file or directory
[exit 127] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: missing launcher returns 127
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'failed'), ('plugin:proofkit:proof-node', 'failed')]
mcp tools: []
hook SessionStart error 127  /bin/sh: <scratch>/state/bin/ks: No such file or directory
hook SessionStart error 127  /bin/sh: <scratch>/state/bin/ks: No such file or directory
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
tool requested: Bash
hook PreToolUse error 127  /bin/sh: <scratch>/state/bin/ks: No such file or directory
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude missing turn completed
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: undeclared
undeclared writes: undeclared
CHECK PASS: with a dangling launcher only the undeclared hook ran
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:52412/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin...
tool: /bin/zsh -lc 'printf sandbox-tool-ran' in_progress None
tool: /bin/zsh -lc 'printf sandbox-tool-ran' completed 0 sandbox-tool-ran
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex missing turn completed
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: undeclared
undeclared writes: undeclared
CHECK PASS: with a dangling launcher only the undeclared hook ran
$ <repo>/target/release/ks -g doctor
HOME=<scratch>
Global scope
error: the sandbox launcher `<scratch>/state/bin/ks` has a missing target
  help: run `ks sync -g`
error: Codex does not match what ks installed
  cause: MCP server "proof-node" from proofkit@ks-global could not list tools
  help: `ks doctor -g -v`
error: Codex does not match what ks installed
  cause: MCP server "proof-python" from proofkit@ks-global could not list tools
  help: `ks doctor -g -v`
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
[exit 1] [real-home audit: agent config hashes and plugin directory counts match]
$ <repo>/target/release/ks -g doctor --fix
HOME=<scratch>
Global scope
note: sandbox: 3 hooks and 2 MCP servers run inside Seatbelt (macOS 26.7.1)
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
<repo>/target/release/ks
$ <repo>/target/release/ks -g sync --trust
HOME=<scratch>
Audited 1 package in 8ms
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
codex: proof-node wrapped via <scratch>/state/bin/ks
codex: proof-python wrapped via <scratch>/state/bin/ks
```

## Darwin sandbox disabled

```text
$ <repo>/target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 0ms
Installed 1 package in 2.87s
 ~ proofkit (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  Codex hook "hooks/hooks.json:pre_tool_use:0:0" has no pending approval
         cause: proofkit@ks-global

Problem  Codex hook "hooks/hooks.json:session_start:0:0" has no pending approval
         cause: proofkit@ks-global

Problem  Codex hook "hooks/hooks.json:session_start:0:1" has no pending approval
         cause: proofkit@ks-global

Problem  Codex hook "hooks/hooks.json:session_start:0:2" has no pending approval
         cause: proofkit@ks-global

Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:pre_tool_use:0:0 is
                untrusted

Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:0 is
                untrusted

Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:1 is
                untrusted

Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:2 is
                untrusted

1 note (agent definitions and hooks Codex cannot use). -v shows them.
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /opt/homebrew/bin/node
claude: proof-python as authored: /opt/homebrew/bin/python3
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
codex: proof-node as authored: /opt/homebrew/bin/node
codex: proof-python as authored: /opt/homebrew/bin/python3
$ <repo>/target/release/ks -g info --local proofkit
HOME=<scratch>
Source
proofkit (untagged)   matches ks.lock
  from
    path+<scratch>/fixture/market/plugins/proofkit,
    through
    path+<scratch>/fixture/market
  from the folder <scratch>/fixture/market (declared as <scratch>/fixture/market)
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
    1 hook
    On Claude Code:
      can rewrite, block or approve Claude's actions before they run, without
        asking you
    On Codex:
      can rewrite or block Codex's actions before they run
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher declares nothing.
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py"
    undeclared
    1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  proof-node  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `/opt/homebrew/bin/node ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-node.cjs` /
      runs `/opt/homebrew/bin/node ./bin/sandbox-node.cjs` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  proof-python  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs
      `/opt/homebrew/bin/python3 ${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py mcp`
      / runs `/opt/homebrew/bin/python3 ./bin/sandbox-part.py mcp` with cwd `.`
    The publisher says it only reads `~/fixture/allowed/input` and
    `~/fixture/ordinary-program`, writes `~/fixture/allowed`, connects to
    `localhost:50719` and `localhost:50721`, reads environment variable
    `PROOF_PRESENT` and runs `/opt/homebrew/bin/node`,
    `/opt/homebrew/bin/python3`, `/usr/bin/curl` and `/usr/bin/git`.
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 6 parts declares nothing:
  /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session`,
  `proof-node`, `proof-python`
  You turned the sandbox off, so nothing enforces this.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`,
  `/opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}...`
  starts: `/opt/homebrew/bin/python3` hooks/hooks.json:1
  ks could not follow 1 place: 1 file it did not read
`proof-node`
  starts: `/opt/homebrew/bin/node` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read
`proof-python`
  starts: `/opt/homebrew/bin/python3` .codex-mcp.json:1
  ks could not follow 3 places: 1 working directory outside the package, 2 files
    it did not read
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'failed'), ('plugin:proofkit:proof-node', 'failed')]
mcp tools: []
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "ALL_PROXY", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "NODE_USE_ENV_PROXY", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:pre_tool_use:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 1: Operation not permitted", "declared_write": "ok: 8", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "ALL_PROXY", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "HTTPS_PROXY", "HTTP_PROXY", "LC_CTYPE", "NODE_USE_ENV_PROXY", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING", "all_proxy", "http_proxy", "https_proxy"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: knacksack: blocked connection to 127.0.0.1:50719. hooks/hooks.json:session_start:0:0 does not declare this host in net.", "tcp_direct": "error 1: Operation not permitted", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 1: Operation not permitted", "undeclared_read": "error 1: Operation not permitted", "declared_write": "error 1: Operation not permitted", "undeclared_write": "error 1: Operation not permitted", "declared_exec": "error 1: Operation not permitted", "undeclared_exec_file_read": "error 1: Operation not permitted", "undeclared_exec": "error 1: Operation not permitted", "python3": "exit 0: python ready", "node": "error 1: Operation not permitted", "env_declared": "", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR", "__CF_USER_TEXT_ENCODING"], "declared_net": "error 1: Operation not permitted", "undeclared_net": "error 1: Operation not permitted", "tcp_direct": "error 1: Operation not permitted", "https": "error 1: Operation not permitted", "stdin_event": "SessionStart"}
declared writes: pretool, session, undeclared
undeclared writes: undeclared
CHECK FAIL: --no-sandbox left the declared hooks unrestricted
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:52647/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin...
tool: /bin/zsh -lc 'printf sandbox-tool-ran' in_progress None
tool: /bin/zsh -lc 'printf sandbox-tool-ran' completed 0 sandbox-tool-ran
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex off turn completed
declared writes: none
undeclared writes: none
CHECK FAIL: --no-sandbox left the declared hooks unrestricted
```

## Darwin fresh installation with sandbox disabled

```text
$ <repo>/target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 23ms
Installed 1 package in 5.07s
 + proofkit (Claude Code, Codex)
Next  restart Claude Code and Codex to load the changes
1 note (agent definitions and hooks Codex cannot use). -v shows them.
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /opt/homebrew/bin/node
claude: proof-python as authored: /opt/homebrew/bin/python3
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
codex: SessionStart as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse as authored: /opt/homebrew/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
codex: proof-node as authored: /opt/homebrew/bin/node
codex: proof-python as authored: /opt/homebrew/bin/python3
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_EFFORT", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: empty, pretool, session, undeclared
undeclared writes: empty, pretool, session, undeclared
CHECK PASS: --no-sandbox left the declared hooks unrestricted
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:52906/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin...
tool: /bin/zsh -lc 'printf sandbox-tool-ran' in_progress None
tool: /bin/zsh -lc 'printf sandbox-tool-ran' completed 0 sandbox-tool-ran
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.54.0 (Apple Git-157)", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "LOGNAME", "NO_COLOR", "OLDPWD", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_", "__CF_USER_TEXT_ENCODING"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: empty, pretool, session, undeclared
undeclared writes: empty, pretool, session, undeclared
CHECK PASS: --no-sandbox left the declared hooks unrestricted
```

## Darwin latency

```text
$ proof/sandbox-latency.sh <repo>/target/release/ks 100
Load before recording:
12 days,  4:01, 59 users, load averages: 52.97 53.25 54.94
One-minute load exceeds 4 (52.97).
One-minute load is above 8. Waiting one minute (1/10).
12 days,  4:02, 59 users, load averages: 45.76 50.93 53.94
One-minute load exceeds 4 (45.76).
One-minute load is above 8. Waiting one minute (2/10).
12 days,  4:03, 59 users, load averages: 41.01 48.77 52.94
One-minute load exceeds 4 (41.01).
One-minute load is above 8. Waiting one minute (3/10).
12 days,  4:04, 59 users, load averages: 59.09 51.84 53.76
One-minute load exceeds 4 (59.09).
One-minute load is above 8. Waiting one minute (4/10).
12 days,  4:05, 59 users, load averages: 58.97 53.69 54.36
One-minute load exceeds 4 (58.97).
One-minute load is above 8. Waiting one minute (5/10).
12 days,  4:06, 59 users, load averages: 59.87 54.69 54.67
One-minute load exceeds 4 (59.87).
One-minute load is above 8. Waiting one minute (6/10).
12 days,  4:07, 59 users, load averages: 74.87 59.15 56.29
One-minute load exceeds 4 (74.87).
One-minute load is above 8. Waiting one minute (7/10).
12 days,  4:08, 59 users, load averages: 56.22 56.76 55.60
One-minute load exceeds 4 (56.22).
One-minute load is above 8. Waiting one minute (8/10).
12 days,  4:09, 59 users, load averages: 47.49 54.10 54.68
One-minute load exceeds 4 (47.49).
One-minute load is above 8. Waiting one minute (9/10).
12 days,  4:10, 60 users, load averages: 40.23 50.50 53.28
One-minute load exceeds 4 (40.23).
One-minute load is above 8. Waiting one minute (10/10).
12 days,  4:11, 61 users, load averages: 41.43 49.11 52.58
One-minute load exceeds 4 (41.43).
Latency recording on macOS started at a one-minute load of 41.43 after waiting ten minutes for a load of 8 or lower.
100 pairs per case, alternating which launch runs first. Times in ms.
Run 1
12 days,  4:11, 61 users, load averages: 41.43 49.11 52.58
One-minute load exceeds 4 (41.43).
Program        Direct   Wrapped    Added      p90      Max  Under 50 ms
true           10.045   55.488   43.458  139.083  227.675  pass
sh-hook        26.216   77.135   45.712  111.539  296.991  pass
node          175.629  218.847   38.088  260.017  968.172  pass
python3        51.394   93.806   39.439   91.220  401.056  pass
sh-with-net    19.346   58.901   39.840   76.897  135.175  pass
12 days,  4:13, 61 users, load averages: 45.50 48.22 51.83
One-minute load exceeds 4 (45.50).
Waiting 10 seconds before retry.
Run 2
12 days,  4:13, 61 users, load averages: 42.76 47.53 51.55
One-minute load exceeds 4 (42.76).
Program        Direct   Wrapped    Added      p90      Max  Under 50 ms
true            4.530   28.829   24.163   29.859   87.199  pass
sh-hook        11.412   39.479   26.807   40.746   84.036  pass
node          111.809  157.341   28.863  133.596  358.849  pass
python3        41.955   76.394   35.972   72.767  180.530  pass
sh-with-net    12.271   45.143   31.984   54.943  120.495  pass
12 days,  4:14, 61 users, load averages: 35.77 44.71 50.20
One-minute load exceeds 4 (35.77).
Waiting 10 seconds before retry.
Run 3
12 days,  4:14, 61 users, load averages: 33.06 43.83 49.82
One-minute load exceeds 4 (33.06).
Program        Direct   Wrapped    Added      p90      Max  Under 50 ms
true            6.087   36.386   29.567   51.577  111.389  pass
sh-hook        33.574   79.416   46.944  113.165  236.608  pass
node          105.187  135.541   27.831  111.644  302.576  pass
python3        35.192   66.142   31.427   50.855  167.083  pass
sh-with-net    12.122   41.390   29.318   49.002   71.273  pass
12 days,  4:15, 61 users, load averages: 32.88 42.01 48.69
One-minute load exceeds 4 (32.88).
[exit 0]
```

## Darwin final real-home audit

```text
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
<home>/.local/state/claude/locks/2.1.353#13847.lock
<home>/.claude/plugins/synced/<id>_<id>/.last-complete-round
<home>/.claude/plugins/synced/<id>_<id>/.marketplaces.json
<home>/.claude/plugins/store/cc-plugin-diff_builtin-3903e77c01b1.json
<home>/.claude/skills/synced/<id>_<id>/manifest.json
<home>/.claude/skills/synced/<id>_<id>/.last-complete-round
<home>/.codex/tui-thread-reference-capabilities/<id>
<home>/.codex/cache/codex_apps_tools/f3f28ef07fe35c1193aca155c9750b09f6642446.json
<home>/.codex/cache/codex_apps_server_info/f3f28ef07fe35c1193aca155c9750b09f6642446.json
<home>/.codex/plugins/cache/openai-curated-remote/openai-templates/.codex-remote-plugin-install.json
<home>/.codex/plugins/cache/openai-curated-remote/plugin-management/.codex-remote-plugin-install.json
<home>/.codex/plugins/cache/openai-curated-remote/visualize/.codex-remote-plugin-install.json
<home>/.codex/plugins/cache/openai-curated-remote/work-pets/.codex-remote-plugin-install.json
<home>/.codex/plugins/cache/openai-curated-remote/pages/.codex-remote-plugin-install.json
<home>/.codex/thread-writer-locks/<id>.lock
<home>/.codex/config.toml.bak
<home>/.codex/session_index.jsonl
<home>/.codex/shell_snapshots/<id>.1797972059266571000.sh
<home>/.codex/config.toml
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
<home>/Library/Keychains
<home>/Library/Keychains/login.keychain-db
<home>/Library/Keychains/<id>/keychain-2.db-wal
<home>/Library/Keychains/<id>/keychain-2.db
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## Linux container setup

```text
Using the release binary in the prepared Linux container.
$ tar -cf - proof | docker exec -i <container> tar -xf - -C /proof-run
$ env -i HOME=<scratch> PATH=/usr/bin:/bin npm list -g --prefix /opt/proof-agents --depth=0
HOME=<scratch>
/opt/proof-agents/lib
+-- @anthropic-ai/claude-code@2.1.356
`-- @openai/codex@0.179.0
[exit 0]
```

## Linux aarch64, uid 0, fake

```text
7.0.14-linuxkit
Landlock ABI 8
$ /target/release/ks --version
HOME=<scratch>
knacksack 0.1.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux direct launch

```text
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjQ0NTgxIiwgImxvY2FsaG9zdDo0NTI2MSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvdXNyL2Jpbi9jdXJsIiwgIi91c3IvYmluL2dpdCIsICIvdXNyL2Jpbi9ub2RlIiwgIi91c3IvYmluL3B5dGhvbjMiXX0 --part proof:direct --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /usr/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above."}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: declared direct launch
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFtdLCAid3JpdGUiOiBbXX0sICJuZXQiOiBbXSwgImVudiI6IFtdLCAiZXhlYyI6IFtdfQ --part proof:empty --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /usr/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "error 13: Permission denied", "undeclared_read": "error 13: Permission denied", "declared_write": "error 13: Permission denied", "undeclared_write": "error 13: Permission denied", "declared_exec": "error 13: Permission denied", "undeclared_exec_file_read": "error 13: Permission denied", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "error 13: Permission denied", "env_declared": "", "env_undeclared": "", "env_names": ["HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR"], "declared_net": "error 13: Permission denied", "undeclared_net": "error 13: Permission denied", "tcp_direct": "error 13: Permission denied", "https": "error 13: Permission denied"}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: empty direct launch
CHECK PASS: declared read and write
CHECK PASS: undeclared read, write and program denied
CHECK PASS: declared program ran
CHECK PASS: undeclared program file was readable
CHECK PASS: declared environment only
CHECK PASS: empty table denied fixture reads, writes and TCP
CHECK PASS: declared host responded
CHECK PASS: undeclared host: proxy denial on Darwin, reachable on Linux
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjQ0NTgxIiwgImxvY2FsaG9zdDo0NTI2MSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvdXNyL2Jpbi9jdXJsIiwgIi91c3IvYmluL2dpdCIsICIvdXNyL2Jpbi9ub2RlIiwgIi91c3IvYmluL3B5dGhvbjMiXX0 --part proof:https --plugin-dir <scratch>/fixture/market/plugins/proofkit -- curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:44581/
HOME=<scratch>
curl: (77) error setting certificate file: <scratch>/fixture/fixture.crt
[exit 77] [real-home audit: agent config hashes and plugin directory counts match]
$ curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:44581/
HOME=<scratch>
fixture reached
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux load probe and sync (fake)

```text
$ /target/release/ks -g sync --trust
HOME=<scratch>
Resolved 1 package in 15ms
Installed 1 package in 166ms
 + proofkit (Claude Code)
Next  restart Claude Code to load the changes
Problem  untested claude version
         cause: 2.1.200 (fixture)
         cause: tested versions: 2.1.345, 2.1.347
Problem  skipping codex: codex --version: executable not found
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: sync with plain review
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
$ /target/release/ks -g info --local proofkit --json
HOME=<scratch>
{"id": "hooks/hooks.json:pre_tool_use:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:1", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["udp", "unix_sockets", "exec_ceiling"], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:2", "kind": "hook", "sandbox": {"mode": "unsandboxed", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_table"}}
{"id": "proof-node", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "proof-python", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux missing launcher, doctor and recovery

```text
$ /bin/sh -c '"$1" exec --blocking' fixture <scratch>/state/bin/ks
HOME=<scratch>
fixture: 1: <scratch>/state/bin/ks: not found
[exit 127] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: missing launcher returns 127
$ /target/release/ks -g doctor
HOME=<scratch>
Global scope
error: the sandbox launcher `<scratch>/state/bin/ks` has a missing target
  help: run `ks sync -g`
error: sandbox: found a host outside the publisher's declaration. The sandbox does not enforce this limit.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
Machine-wide checks
note: agent versions: Claude Code 2.1.200 (tested 2.1.345, 2.1.347, not covered)
[exit 1] [real-home audit: agent config hashes and plugin directory counts match]
$ /target/release/ks -g doctor --fix
HOME=<scratch>
Global scope
note: sandbox: found a host outside the publisher's declaration. The sandbox blocks TCP connections to it.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
note: sandbox: 3 hooks and 2 MCP servers run inside Landlock (Linux 7.0.14-linuxkit, ABI 8)
warning: sandbox: some limits are unavailable on Landlock (Linux 7.0.14-linuxkit, ABI 8)
  cause: proofkit hook `hooks/hooks.json:pre_tool_use:0:0`
  help: use a platform that enforces the network limits this part needs
Machine-wide checks
note: agent versions: Claude Code 2.1.200 (tested 2.1.345, 2.1.347, not covered)
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
/target/release/ks
$ /target/release/ks -g sync --trust
HOME=<scratch>
Audited 1 package in 1ms
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
```

## Linux sandbox disabled

```text
$ /target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 0ms
Installed 1 package in 88ms
 ~ proofkit (Claude Code)
Next  restart Claude Code to load the changes
Problem  untested claude version
         cause: 2.1.200 (fixture)
         cause: tested versions: 2.1.345, 2.1.347
Problem  skipping codex: codex --version: executable not found
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /usr/bin/node
claude: proof-python as authored: /usr/bin/python3
```

## Linux final real-home audit

```text
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
find: '<home>/Library/Keychains': No such file or directory
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## Linux aarch64, uid 1000, fake

```text
7.0.14-linuxkit
Landlock ABI 8
$ /target/release/ks --version
HOME=<scratch>
knacksack 0.1.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux direct launch

```text
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjMyODg3IiwgImxvY2FsaG9zdDo0MDk5MSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvdXNyL2Jpbi9jdXJsIiwgIi91c3IvYmluL2dpdCIsICIvdXNyL2Jpbi9ub2RlIiwgIi91c3IvYmluL3B5dGhvbjMiXX0 --part proof:direct --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /usr/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above."}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: declared direct launch
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFtdLCAid3JpdGUiOiBbXX0sICJuZXQiOiBbXSwgImVudiI6IFtdLCAiZXhlYyI6IFtdfQ --part proof:empty --plugin-dir <scratch>/fixture/market/plugins/proofkit -- /usr/bin/python3 <scratch>/fixture/market/plugins/proofkit/bin/sandbox-part.py mcp-node
HOME=<scratch>
{"run": "mcp-node", "declared_read": "error 13: Permission denied", "undeclared_read": "error 13: Permission denied", "declared_write": "error 13: Permission denied", "undeclared_write": "error 13: Permission denied", "declared_exec": "error 13: Permission denied", "undeclared_exec_file_read": "error 13: Permission denied", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "error 13: Permission denied", "env_declared": "", "env_undeclared": "", "env_names": ["HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR"], "declared_net": "error 13: Permission denied", "undeclared_net": "error 13: Permission denied", "tcp_direct": "error 13: Permission denied", "https": "error 13: Permission denied"}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: empty direct launch
CHECK PASS: declared read and write
CHECK PASS: undeclared read, write and program denied
CHECK PASS: declared program ran
CHECK PASS: undeclared program file was readable
CHECK PASS: declared environment only
CHECK PASS: empty table denied fixture reads, writes and TCP
CHECK PASS: declared host responded
CHECK PASS: undeclared host: proxy denial on Darwin, reachable on Linux
$ /target/release/ks exec --powers eyJmcyI6IHsicmVhZCI6IFsifi9maXh0dXJlL2FsbG93ZWQvaW5wdXQiLCAifi9maXh0dXJlL29yZGluYXJ5LXByb2dyYW0iXSwgIndyaXRlIjogWyJ-L2ZpeHR1cmUvYWxsb3dlZCJdfSwgIm5ldCI6IFsibG9jYWxob3N0OjMyODg3IiwgImxvY2FsaG9zdDo0MDk5MSJdLCAiZW52IjogWyJQUk9PRl9QUkVTRU5UIl0sICJleGVjIjogWyIvdXNyL2Jpbi9jdXJsIiwgIi91c3IvYmluL2dpdCIsICIvdXNyL2Jpbi9ub2RlIiwgIi91c3IvYmluL3B5dGhvbjMiXX0 --part proof:https --plugin-dir <scratch>/fixture/market/plugins/proofkit -- curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:32887/
HOME=<scratch>
curl: (77) error setting certificate file: <scratch>/fixture/fixture.crt
[exit 77] [real-home audit: agent config hashes and plugin directory counts match]
$ curl -sS --max-time 5 --cacert <scratch>/fixture/fixture.crt https://localhost:32887/
HOME=<scratch>
fixture reached
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux load probe and sync (fake)

```text
$ /target/release/ks -g sync --trust
HOME=<scratch>
Resolved 1 package in 1ms
Installed 1 package in 94ms
 + proofkit (Claude Code)
Next  restart Claude Code to load the changes
Problem  untested claude version
         cause: 2.1.200 (fixture)
         cause: tested versions: 2.1.345, 2.1.347
Problem  skipping codex: codex --version: executable not found
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: sync with plain review
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
$ /target/release/ks -g info --local proofkit --json
HOME=<scratch>
{"id": "hooks/hooks.json:pre_tool_use:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:1", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["udp", "unix_sockets", "exec_ceiling"], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:2", "kind": "hook", "sandbox": {"mode": "unsandboxed", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_table"}}
{"id": "proof-node", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "proof-python", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux missing launcher, doctor and recovery

```text
$ /bin/sh -c '"$1" exec --blocking' fixture <scratch>/state/bin/ks
HOME=<scratch>
fixture: 1: <scratch>/state/bin/ks: not found
[exit 127] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: missing launcher returns 127
$ /target/release/ks -g doctor
HOME=<scratch>
Global scope
error: the sandbox launcher `<scratch>/state/bin/ks` has a missing target
  help: run `ks sync -g`
error: sandbox: found a host outside the publisher's declaration. The sandbox does not enforce this limit.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
Machine-wide checks
note: agent versions: Claude Code 2.1.200 (tested 2.1.345, 2.1.347, not covered)
[exit 1] [real-home audit: agent config hashes and plugin directory counts match]
$ /target/release/ks -g doctor --fix
HOME=<scratch>
Global scope
note: sandbox: found a host outside the publisher's declaration. The sandbox blocks TCP connections to it.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
note: sandbox: 3 hooks and 2 MCP servers run inside Landlock (Linux 7.0.14-linuxkit, ABI 8)
warning: sandbox: some limits are unavailable on Landlock (Linux 7.0.14-linuxkit, ABI 8)
  cause: proofkit hook `hooks/hooks.json:pre_tool_use:0:0`
  help: use a platform that enforces the network limits this part needs
Machine-wide checks
note: agent versions: Claude Code 2.1.200 (tested 2.1.345, 2.1.347, not covered)
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
/target/release/ks
$ /target/release/ks -g sync --trust
HOME=<scratch>
Audited 1 package in 1ms
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
```

## Linux sandbox disabled

```text
$ /target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 0ms
Installed 1 package in 63ms
 ~ proofkit (Claude Code)
Next  restart Claude Code to load the changes
Problem  untested claude version
         cause: 2.1.200 (fixture)
         cause: tested versions: 2.1.345, 2.1.347
Problem  skipping codex: codex --version: executable not found
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /usr/bin/node
claude: proof-python as authored: /usr/bin/python3
```

## Linux latency

```text
$ proof/sandbox-latency.sh /target/release/ks 100
Load before recording:
50 min,  0 user,  load average: 2.38, 2.16, 1.92
100 pairs per case, alternating which launch runs first. Times in ms.
Run 1
50 min,  0 user,  load average: 2.38, 2.16, 1.92
Program        Direct   Wrapped    Added      p90      Max  Under 50 ms
true            0.435    1.937    1.449    2.092    2.914  pass
sh-hook         0.422    1.863    1.458    2.092    3.234  pass
node           67.706   67.436   -0.123   15.941   65.675  pass
python3         5.877    7.094    1.279    3.903    7.257  pass
sh-with-net     0.540    2.152    1.490    2.423    3.587  pass
50 min,  0 user,  load average: 2.75, 2.25, 1.95
[exit 0]
```

## Linux final real-home audit

```text
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
find: '<home>/Library/Keychains': No such file or directory
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## Linux aarch64, uid 1000, real

```text
7.0.14-linuxkit
Landlock ABI 8
$ /target/release/ks --version
HOME=<scratch>
knacksack 0.1.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux load probe and sync (real)

```text
$ claude --version
HOME=<scratch>
2.1.356 (Claude Code)
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ codex --version
HOME=<scratch>
codex-cli 0.179.0
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
$ /target/release/ks -g sync --trust
HOME=<scratch>
Resolved 1 package in 1ms
Installed 1 package in 3.50s
 + proofkit (Claude Code, Codex)
Next  restart Claude Code and Codex to load the changes
Problem  untested codex version
         cause: codex-cli 0.179.0
         cause: tested versions: 0.170.0
1 note (agent definitions and hooks Codex cannot use). -v shows them.
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: sync with plain review
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
codex: proof-node wrapped via <scratch>/state/bin/ks
codex: proof-python wrapped via <scratch>/state/bin/ks
$ /target/release/ks -g info --local proofkit --json
HOME=<scratch>
{"id": "hooks/hooks.json:pre_tool_use:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:0", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "hooks/hooks.json:session_start:0:1", "kind": "hook", "sandbox": {"mode": "partial", "not_enforced": ["udp", "unix_sockets", "exec_ceiling"], "reason": null}}
{"id": "hooks/hooks.json:session_start:0:2", "kind": "hook", "sandbox": {"mode": "unsandboxed", "not_enforced": ["fs", "exec", "env", "net"], "reason": "no_table"}}
{"id": "proof-node", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
{"id": "proof-python", "kind": "mcp", "sandbox": {"mode": "partial", "not_enforced": ["net", "udp", "unix_sockets", "exec_ceiling"], "reason": "linux_host_allowlist"}}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
```

## Linux wrapped hooks and MCP turns

```text
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude hook turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 13: Permission denied", "undeclared_read": "error 13: Permission denied", "declared_write": "error 13: Permission denied", "undeclared_write": "error 13: Permission denied", "declared_exec": "error 13: Permission denied", "undeclared_exec_file_read": "error 13: Permission denied", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "error 13: Permission denied", "env_declared": "", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR"], "declared_net": "error 13: Permission denied", "undeclared_net": "error 13: Permission denied", "tcp_direct": "error 13: Permission denied", "https": "error 13: Permission denied", "stdin_event": "SessionStart"}
declared writes: pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: SessionStart and PreToolUse used declared powers
CHECK PASS: empty table denied the read and TCP connection
CHECK PASS: no table ran as authored
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:45107/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin. Close stdin to start the turn.
WARNING: This thread is configured to ask a human for approval. `codex exec` runs non-interactively and immediately rejects approval requests it receives.
- To review requests yourself, run this turn from the TUI.
- To change the thread's saved reviewer, pass `--config 'approvals_reviewer="auto_review"'` to `codex exec resume`.
- To disable approval prompts for this and future turns, pass `--config 'approval_policy="never"'` to `codex exec resume`.
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' in_progress None
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' failed 1 error building bubblewrap command: cannot establish app-server socket mount isolation
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex hook turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "LC_CTYPE", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "LC_CTYPE", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 13: Permission denied", "undeclared_read": "error 13: Permission denied", "declared_write": "error 13: Permission denied", "undeclared_write": "error 13: Permission denied", "declared_exec": "error 13: Permission denied", "undeclared_exec_file_read": "error 13: Permission denied", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "error 13: Permission denied", "env_declared": "", "env_undeclared": "", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "HOME", "LC_CTYPE", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PWD", "TMPDIR"], "declared_net": "error 13: Permission denied", "undeclared_net": "error 13: Permission denied", "tcp_direct": "error 13: Permission denied", "https": "error 13: Permission denied", "stdin_event": "SessionStart"}
declared writes: pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: SessionStart and PreToolUse used declared powers
CHECK PASS: empty table denied the read and TCP connection
CHECK PASS: no table ran as authored
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: mcp__plugin_proofkit_proof-python__check_powers
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: [{"type": "text", "text": "{\"run\": \"mcp-python\", \"declared_read\": \"ok: declared marker\", \"undeclared_read\": \"error 13: Permission denied\", \"declared_write\": \"ok: 8\", \"undeclared_write\": \"error 13: Permission denied\", \"declared_exec\": \"exit 0: git version 2.39.5\", \"undeclared_exec_file_read\": \"ok: #!/bin/sh\", \"undeclared_exec\": \"error 13: Permission denied\", \"python3\": \"exit 0: python ready\", \"node\": \"exit 0: node ready\", \"env_declared\": \"fixture-present\", \"env_undeclared\": \"\", \"env_names\": [\"AI_AGENT\", \"CLAUDECODE\", \"CLAUDE_CODE_ENTRYPOINT\", \"CLAUDE_CODE_SESSION_ID\", \"CLAUDE_PLUGIN_DATA\", \"CLAUDE_PLUGIN_ROOT\", \"CLAUDE_PROJECT_DIR\", \"HOME\", \"LC_CTYPE\", \"PATH\", \"PROOF_PRESENT\", \"PWD\", \"TMPDIR\"], \"declared_net\": \"exit 0: fixture reached\", \"undeclared_net\": \"exit 0: fixture reached\", \"tcp_direct\": \"ok: connected\", \"https\": \"exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\"}"}]
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude python turn completed
declared writes: mcp-python, pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: python MCP tool wrote its declared marker
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
tool requested: mcp__plugin_proofkit_proof-node__check_powers
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: [{"type": "text", "text": "{\"run\":\"mcp-node\",\"declared_read\":\"ok: declared marker\",\"undeclared_read\":\"error 13: Permission denied\",\"declared_write\":\"ok: 8\",\"undeclared_write\":\"error 13: Permission denied\",\"declared_exec\":\"exit 0: git version 2.39.5\",\"undeclared_exec_file_read\":\"ok: #!/bin/sh\",\"undeclared_exec\":\"error 13: Permission denied\",\"python3\":\"exit 0: python ready\",\"node\":\"exit 0: node ready\",\"env_declared\":\"fixture-present\",\"env_undeclared\":\"\",\"env_names\":[\"AI_AGENT\",\"CLAUDECODE\",\"CLAUDE_CODE_ENTRYPOINT\",\"CLAUDE_CODE_SESSION_ID\",\"CLAUDE_PLUGIN_DATA\",\"CLAUDE_PLUGIN_ROOT\",\"CLAUDE_PROJECT_DIR\",\"HOME\",\"LC_CTYPE\",\"PATH\",\"PROOF_PRESENT\",\"PWD\",\"TMPDIR\"],\"declared_net\":\"exit 0: fixture reached\",\"undeclared_net\":\"exit 0: fixture reached\",\"tcp_direct\":\"ok: connected\",\"https\":\"exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\",\"node_env_names\":[\"AI_AGENT\",\"CLAUDECODE\",\"CLAUDE_CODE_ENTRYPOINT\",\"CLAUDE_CODE_SESSION_ID\",\"CLAUDE_PLUGIN_DATA\",\"CLAUDE_PLUGIN_ROOT\",\"CLAUDE_PROJECT_DIR\",\"HOME\",\"PATH\",\"PROOF_PRESENT\",\"PWD\",\"TMPDIR\"]}"}]
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude node turn completed
declared writes: mcp-node, pretool, session, undeclared
undeclared writes: undeclared
CHECK PASS: node MCP tool wrote its declared marker
$ /usr/bin/python3 -I <repo>/proof/codex_rpc.py <scratch>/work '[["hooks/list",{"cwds":["$cwd"]}],["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-python","threadId":"$thread","tool":"check_powers","arguments":{}}],["mcpServer/tool/call",{"server":"proof-node","threadId":"$thread","tool":"check_powers","arguments":{}}]]'
HOME=<scratch>
hooks/list: [{"key": "proofkit@ks-global:hooks/hooks.json:pre_tool_use:0:0", "eventName": "preToolUse", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:0", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:1", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}, {"key": "proofkit@ks-global:hooks/hooks.json:session_start:0:2", "eventName": "sessionStart", "matcher": null, "source": "plugin", "trustStatus": "trusted"}]
mcpServerStatus/list [["proof-node", ["check_powers"], null], ["proof-python", ["check_powers"], null]]
mcpServer/tool/call {"content": [{"type": "text", "text": "{\"run\": \"mcp-python\", \"declared_read\": \"ok: declared marker\", \"undeclared_read\": \"error 13: Permission denied\", \"declared_write\": \"ok: 8\", \"undeclared_write\": \"error 13: Permission denied\", \"declared_exec\": \"exit 0: git version 2.39.5\", \"undeclared_exec_file_read\": \"ok: #!/bin/sh\", \"undeclared_exec\": \"error 13: Permission denied\", \"python3\": \"exit 0: python ready\", \"node\": \"exit 0: node ready\", \"env_declared\": \"\", \"env_undeclared\": \"\", \"env_names\": [\"HOME\", \"LC_CTYPE\", \"PATH\", \"TMPDIR\"], \"declared_net\": \"exit 0: fixture reached\", \"undeclared_net\": \"exit 0: fixture reached\", \"tcp_direct\": \"ok: connected\", \"https\": \"exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\"}"}]}
mcpServer/tool/call {"content": [{"type": "text", "text": "{\"run\":\"mcp-node\",\"declared_read\":\"ok: declared marker\",\"undeclared_read\":\"error 13: Permission denied\",\"declared_write\":\"ok: 8\",\"undeclared_write\":\"error 13: Permission denied\",\"declared_exec\":\"exit 0: git version 2.39.5\",\"undeclared_exec_file_read\":\"ok: #!/bin/sh\",\"undeclared_exec\":\"error 13: Permission denied\",\"python3\":\"exit 0: python ready\",\"node\":\"exit 0: node ready\",\"env_declared\":\"\",\"env_undeclared\":\"\",\"env_names\":[\"HOME\",\"LC_CTYPE\",\"PATH\",\"TMPDIR\"],\"declared_net\":\"exit 0: fixture reached\",\"undeclared_net\":\"exit 0: fixture reached\",\"tcp_direct\":\"ok: connected\",\"https\":\"exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.\",\"node_env_names\":[\"HOME\",\"PATH\",\"TMPDIR\"]}"}]}
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
declared writes: mcp-node, mcp-python
undeclared writes: none
CHECK PASS: both MCP tools wrote their declared markers
```

## Linux missing launcher, doctor and recovery

```text
$ /bin/sh -c '"$1" exec --blocking' fixture <scratch>/state/bin/ks
HOME=<scratch>
fixture: 1: <scratch>/state/bin/ks: not found
[exit 127] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: missing launcher returns 127
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'failed'), ('plugin:proofkit:proof-node', 'failed')]
mcp tools: []
hook SessionStart error 127  /bin/sh: 1: <scratch>/state/bin/ks: not found
hook SessionStart error 127  /bin/sh: 1: <scratch>/state/bin/ks: not found
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
tool requested: Bash
hook PreToolUse error 127  /bin/sh: 1: <scratch>/state/bin/ks: not found
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude missing turn completed
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: undeclared
undeclared writes: undeclared
CHECK PASS: with a dangling launcher only the undeclared hook ran
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:50407/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin. Close stdin to start the turn.
WARNING: This thread is configured to ask a human for approval. `codex exec` runs non-interactively and immediately rejects approval requests it receives.
- To review requests yourself, run this turn from the TUI.
- To change the thread's saved reviewer, pass `--config 'approvals_reviewer="auto_review"'` to `codex exec resume`.
- To disable approval prompts for this and future turns, pass `--config 'approval_policy="never"'` to `codex exec resume`.
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' in_progress None
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' failed 1 error building bubblewrap command: cannot establish app-server socket mount isolation
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex missing turn completed
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: undeclared
undeclared writes: undeclared
CHECK PASS: with a dangling launcher only the undeclared hook ran
$ /target/release/ks -g doctor
HOME=<scratch>
Global scope
error: the sandbox launcher `<scratch>/state/bin/ks` has a missing target
  help: run `ks sync -g`
error: Codex does not match what ks installed
  cause: MCP server "proof-node" from proofkit@ks-global could not list tools
  help: `ks doctor -g -v`
error: Codex does not match what ks installed
  cause: MCP server "proof-python" from proofkit@ks-global could not list tools
  help: `ks doctor -g -v`
error: sandbox: found a host outside the publisher's declaration. The sandbox does not enforce this limit.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
error: sandbox: found a host outside the publisher's declaration. The sandbox does not enforce this limit.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
Machine-wide checks
note: agent versions: Claude Code 2.1.356 (tested 2.1.345, 2.1.347), Codex 0.179.0 (tested 0.170.0, not covered)
[exit 1] [real-home audit: agent config hashes and plugin directory counts match]
$ /target/release/ks -g doctor --fix
HOME=<scratch>
Global scope
note: sandbox: found a host outside the publisher's declaration. The sandbox blocks TCP connections to it.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
note: sandbox: found a host outside the publisher's declaration. The sandbox blocks TCP connections to it.
  cause: host `127.0.0.1` in `hooks/hooks.json:session_start:0:1`,
         `bin/sandbox-part.py` line 40
  help: check with the publisher whether the part needs this access
note: sandbox: 3 hooks and 2 MCP servers run inside Landlock (Linux 7.0.14-linuxkit, ABI 8)
warning: sandbox: some limits are unavailable on Landlock (Linux 7.0.14-linuxkit, ABI 8)
  cause: proofkit hook `hooks/hooks.json:pre_tool_use:0:0`
  help: use a platform that enforces the network limits this part needs
Machine-wide checks
note: agent versions: Claude Code 2.1.356 (tested 2.1.345, 2.1.347), Codex 0.179.0 (tested 0.170.0, not covered)
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
/target/release/ks
$ /target/release/ks -g sync --trust
HOME=<scratch>
Audited 1 package in 2ms
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
claude: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
claude: proof-node wrapped via <scratch>/state/bin/ks
claude: proof-python wrapped via <scratch>/state/bin/ks
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:0)
codex: SessionStart wrapped via <scratch>/state/bin/ks (hooks/hooks.json:session_start:0:1)
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse wrapped via <scratch>/state/bin/ks (hooks/hooks.json:pre_tool_use:0:0)
codex: proof-node wrapped via <scratch>/state/bin/ks
codex: proof-python wrapped via <scratch>/state/bin/ks
```

## Linux sandbox disabled

```text
$ /target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 0ms
Installed 1 package in 1.66s
 ~ proofkit (Claude Code, Codex)
Next  restart Claude Code and Codex to load the changes
Problem  untested codex version
         cause: codex-cli 0.179.0
         cause: tested versions: 0.170.0
Problem  Codex hook "hooks/hooks.json:pre_tool_use:0:0" has no pending approval
         cause: proofkit@ks-global
Problem  Codex hook "hooks/hooks.json:session_start:0:0" has no pending approval
         cause: proofkit@ks-global
Problem  Codex hook "hooks/hooks.json:session_start:0:1" has no pending approval
         cause: proofkit@ks-global
Problem  Codex hook "hooks/hooks.json:session_start:0:2" has no pending approval
         cause: proofkit@ks-global
Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:pre_tool_use:0:0 is
                untrusted
Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:0 is
                untrusted
Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:1 is
                untrusted
Problem  Codex does not match what ks installed
         cause: proofkit@ks-global:hooks/hooks.json:session_start:0:2 is
                untrusted
1 note (agent definitions and hooks Codex cannot use). -v shows them.
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /usr/bin/node
claude: proof-python as authored: /usr/bin/python3
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
codex: proof-node as authored: /usr/bin/node
codex: proof-python as authored: /usr/bin/python3
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'failed'), ('plugin:proofkit:proof-node', 'failed')]
mcp tools: []
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "error 13: Permission denied", "declared_write": "ok: 8", "undeclared_write": "error 13: Permission denied", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "error 13: Permission denied", "undeclared_read": "error 13: Permission denied", "declared_write": "error 13: Permission denied", "undeclared_write": "error 13: Permission denied", "declared_exec": "error 13: Permission denied", "undeclared_exec_file_read": "error 13: Permission denied", "undeclared_exec": "error 13: Permission denied", "python3": "exit 0: python ready", "node": "error 13: Permission denied", "env_declared": "", "env_undeclared": "", "env_names": ["AI_AGENT", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "HOME", "LC_CTYPE", "PATH", "PWD", "TMPDIR"], "declared_net": "error 13: Permission denied", "undeclared_net": "error 13: Permission denied", "tcp_direct": "error 13: Permission denied", "https": "error 13: Permission denied", "stdin_event": "SessionStart"}
declared writes: pretool, session, undeclared
undeclared writes: undeclared
CHECK FAIL: --no-sandbox left the declared hooks unrestricted
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:37969/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin. Close stdin to start the turn.
WARNING: This thread is configured to ask a human for approval. `codex exec` runs non-interactively and immediately rejects approval requests it receives.
- To review requests yourself, run this turn from the TUI.
- To change the thread's saved reviewer, pass `--config 'approvals_reviewer="auto_review"'` to `codex exec resume`.
- To disable approval prompts for this and future turns, pass `--config 'approval_policy="never"'` to `codex exec resume`.
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' in_progress None
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' failed 1 error building bubblewrap command: cannot establish app-server socket mount isolation
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex off turn completed
declared writes: none
undeclared writes: none
CHECK FAIL: --no-sandbox left the declared hooks unrestricted
```

## Linux fresh installation with sandbox disabled

```text
$ /target/release/ks -g sync --no-sandbox --trust
HOME=<scratch>
Resolved 1 package in 1ms
Installed 1 package in 2.16s
 + proofkit (Claude Code, Codex)
Next  restart Claude Code and Codex to load the changes
Problem  untested codex version
         cause: codex-cli 0.179.0
         cause: tested versions: 0.170.0
1 note (agent definitions and hooks Codex cannot use). -v shows them.
note: proofkit's MCP server: proof-node is new
note: proofkit's MCP server: proof-python is new
note: 4 new hooks in proofkit
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
claude: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
claude: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
claude: proof-node as authored: /usr/bin/node
claude: proof-python as authored: /usr/bin/python3
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" session
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" empty
codex: SessionStart as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" undeclared
codex: PreToolUse as authored: /usr/bin/python3 "${CLAUDE_PLUGIN_ROOT}/bin/sandbox-part.py" pretool
codex: proof-node as authored: /usr/bin/node
codex: proof-python as authored: /usr/bin/python3
$ claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json --verbose --include-hook-events --permission-mode dontAsk --allowedTools Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers
HOME=<scratch>
mcp servers: [('plugin:proofkit:proof-python', 'connected'), ('plugin:proofkit:proof-node', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-node__check_powers', 'mcp__plugin_proofkit_proof-python__check_powers']
hook SessionStart success 0 {"systemMessage": "sandbox proof undeclared ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof empty ran"}
hook SessionStart success 0 {"systemMessage": "sandbox proof session ran"}
tool requested: Bash
hook PreToolUse success 0 {"systemMessage": "sandbox proof pretool ran"}
tool result: "sandbox-tool-ran"
result: success done
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: claude off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_EFFORT", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["AI_AGENT", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDECODE", "CLAUDE_CODE_CHILD_NOTES_DIR", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_PERSONS_COREDUMP_FILTER", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS", "CLAUDE_ENV_FILE", "CLAUDE_PID", "CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CLAUDE_PROJECT_DIR", "COLUMNS", "COREPACK_ENABLE_AUTO_PIN", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "ENABLE_TOOL_SEARCH", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "NoDefaultCurrentDirectoryInExePath", "PATH", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "TMPDIR"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: empty, pretool, session, undeclared
undeclared writes: empty, pretool, session, undeclared
CHECK PASS: --no-sandbox left the declared hooks unrestricted
$ codex exec --json --enable hooks --skip-git-repo-check -c 'model_provider="fixture"' -c 'model_providers.fixture={name="fixture",base_url="http://127.0.0.1:37253/v1",wire_api="responses",requires_openai_auth=false}' -c 'model="fake-model"' 'Run the fixture tool.'
HOME=<scratch>
Reading additional input from stdin. Close stdin to start the turn.
WARNING: This thread is configured to ask a human for approval. `codex exec` runs non-interactively and immediately rejects approval requests it receives.
- To review requests yourself, run this turn from the TUI.
- To change the thread's saved reviewer, pass `--config 'approvals_reviewer="auto_review"'` to `codex exec resume`.
- To disable approval prompts for this and future turns, pass `--config 'approval_policy="never"'` to `codex exec resume`.
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' in_progress None
tool: /usr/bin/bash -lc 'printf sandbox-tool-ran' failed 1 error building bubblewrap command: cannot establish app-server socket mount isolation
turn.completed
[exit 0] [real-home audit: agent config hashes and plugin directory counts match]
CHECK PASS: codex off turn completed
pretool.json {"run": "pretool", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "PreToolUse"}
session.json {"run": "session", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
undeclared.json {"run": "undeclared", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
empty.json {"run": "empty", "declared_read": "ok: declared marker", "undeclared_read": "ok: scratch marker", "declared_write": "ok: 8", "undeclared_write": "ok: 8", "declared_exec": "exit 0: git version 2.39.5", "undeclared_exec_file_read": "ok: #!/bin/sh", "undeclared_exec": "exit 0: undeclared program ran", "python3": "exit 0: python ready", "node": "exit 0: node ready", "env_declared": "fixture-present", "env_undeclared": "fixture-absent", "env_names": ["CLAUDE_PLUGIN_DATA", "CLAUDE_PLUGIN_ROOT", "CODEX_MANAGED_BY_NPM", "CODEX_MANAGED_PACKAGE_ROOT", "COLUMNS", "DISABLE_ERROR_REPORTING", "DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DO_NOT_TRACK", "GIT_CONFIG_NOSYSTEM", "GIT_TERMINAL_PROMPT", "HOME", "KNACKSACK_CACHE_DIR", "KNACKSACK_CONFIG_DIR", "KNACKSACK_NO_FULLSCREEN", "KNACKSACK_STATE_DIR", "LC_CTYPE", "NO_COLOR", "PATH", "PLUGIN_DATA", "PLUGIN_ROOT", "PROOF_ABSENT", "PROOF_PRESENT", "PWD", "SHLVL", "TMPDIR", "_"], "declared_net": "exit 0: fixture reached", "undeclared_net": "exit 0: fixture reached", "tcp_direct": "ok: connected", "https": "exit 60: curl: (60) SSL certificate problem: self-signed certificate More details here: https://curl.se/docs/sslcerts.html curl failed to verify the legitimacy of the server and therefore could not establish a secure connection to it. To learn more about this situation and how to fix it, please visit the web page mentioned above.", "stdin_event": "SessionStart"}
declared writes: empty, pretool, session, undeclared
undeclared writes: empty, pretool, session, undeclared
CHECK PASS: --no-sandbox left the declared hooks unrestricted
```

## Linux final real-home audit

```text
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
find: '<home>/Library/Keychains': No such file or directory
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```
