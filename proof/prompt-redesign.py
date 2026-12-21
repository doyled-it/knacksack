#!/usr/bin/env python3
"""Drive the real ks binary on a pseudo terminal and print the prompt redesign transcript.

Everything runs under scratch HOMEs. The real claude and codex are on PATH only so ks can
read their versions. Needs `uv` for the terminal emulator (pyte).

usage: uv run --no-project --with pyte python proof/prompt-redesign.py <ks> [--baseline <old-ks>] > docs/proof/prompt-redesign.md

Run it only with a person's approval from a build of this branch. With --baseline it also
runs the same unattended and --json commands with an older ks and reports whether the bytes match.
"""
import fcntl
import os
import pty
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time

import pyte

ARGS = sys.argv[1:]
BASELINE = None
if "--baseline" in ARGS:
    at = ARGS.index("--baseline")
    BASELINE = os.path.abspath(ARGS[at + 1])
    del ARGS[at : at + 2]
KS = os.path.abspath(ARGS[0])
OUT = tempfile.mkdtemp(prefix="ks-prompt-redesign-")
CLAUDE = shutil.which("claude")
CODEX = shutil.which("codex")
WORK = os.path.realpath(tempfile.mkdtemp())
REAL_HOME = os.path.expanduser("~")
REAL_CONFIGS = [os.path.join(REAL_HOME, ".claude", "settings.json"), os.path.join(REAL_HOME, ".codex", "config.toml")]


def digest(path):
    import hashlib

    try:
        return hashlib.sha256(open(path, "rb").read()).hexdigest()[:12]
    except OSError:
        return "absent"


BEFORE = {path: digest(path) for path in REAL_CONFIGS}

class DimScreen(pyte.Screen):
    """pyte does not track dim (SGR 2); carry it in the italics flag, which ks never uses."""

    def select_graphic_rendition(self, *attrs, **kwargs):
        mapped = [3 if a == 2 else 23 if a == 22 else a for a in attrs]
        if 22 in attrs:
            mapped.append(22)
        super().select_graphic_rendition(*mapped, **kwargs)


SGR_FG = {"black": 30, "red": 31, "green": 32, "brown": 33, "blue": 34, "magenta": 35, "cyan": 36, "white": 37}


FIXTURES = {
 "claude-security/.claude-plugin/plugin.json": [
  "{\"name\":\"claude-security\",\"version\":\"0.13.1\",\"description\":\"Security scanning fixture\"}\n",
  False
 ],
 "claude-security/hooks/hooks.json": [
  "{\"modules\":[\"./live/register.js\"],\"hooks\":{\n\"PermissionRequest\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" unanswered || true\"}]}],\n\"PostToolUse\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" metrics || true\"},{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" tip push || true\"},{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" tip pr || true\"}]}],\n\"PreToolUse\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" guard || true\"}]}],\n\"PostToolUseFailure\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" metrics || true\"}]}],\n\"UserPromptExpansion\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" banner\"},{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\\\" turn || true\"}]}]}}\n",
  False
 ],
 "claude-security/hooks/hooks.sh": [
  "#!/bin/sh\nexit 0\n",
  False
 ],
 "claude-security/hooks/live/register.js": [
  "export {};\n",
  False
 ],
 "claude-security/skills/threat-model/SKILL.md": [
  "---\nname: threat-model\ndescription: Model threats.\nhooks:\n  PreToolUse:\n    - hooks:\n        - type: command\n          command: sh \"${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh\" bound || true\n---\nModel the threats.\n",
  False
 ],
 "fetcher/.claude-plugin/plugin.json": [
  "{\"name\":\"fetcher\",\"version\":\"0.3.0\",\"description\":\"Fixture: unpinned launcher, remote server, script argument URL\"}\n",
  False
 ],
 "fetcher/.mcp.json": [
  "{\"mcpServers\":{\"search\":{\"command\":\"npx\",\"args\":[\"-y\",\"search-mcp@latest\"]},\"remote\":{\"type\":\"http\",\"url\":\"https://mcp.example.org/v1\"}}}\n",
  False
 ],
 "fetcher/hooks/hooks.json": [
  "{\"hooks\":{\"PostToolUse\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"sh \\\"${CLAUDE_PLUGIN_ROOT}/hooks/sync.sh\\\" https://updates.example.org/rules.sh\"}]}]}}\n",
  False
 ],
 "fetcher/hooks/sync.sh": [
  "#!/bin/sh\nexit 0\n",
  True
 ],
 "nonfiction-superpowers/.claude-plugin/plugin.json": [
  "{\"name\":\"nonfiction-superpowers\",\"version\":\"1.2.0\",\"description\":\"Writing skills fixture\"}\n",
  False
 ],
 "nonfiction-superpowers/hooks/hooks.json": [
  "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"\\\"${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd\\\" session-start\"}]}]}}\n",
  False
 ],
 "nonfiction-superpowers/hooks/run-hook.cmd": [
  "#!/bin/sh\nexit 0\n",
  True
 ],
 "nonfiction-superpowers/ks.toml": [
  "[hooks.\"hooks/hooks.json:session_start:0:0\"]\nexec = [\"bash\", \"dirname\", \"where\"]\nfs.read = [\"/Users\"]\n",
  False
 ],
 "plain-skill/.claude-plugin/plugin.json": [
  "{\"name\":\"plain-skill\",\"version\":\"1.0.0\",\"description\":\"x\"}\n",
  False
 ],
 "plain-skill/skills/plain/SKILL.md": [
  "---\nname: plain\ndescription: Plain.\n---\nHello.\n",
  False
 ]
}


def write_fixture(base, name):
    for path, (text, executable) in FIXTURES.items():
        if path.split("/")[0] != name:
            continue
        target = os.path.join(base, path)
        os.makedirs(os.path.dirname(target), exist_ok=True)
        with open(target, "w") as handle:
            handle.write(text)
        if executable:
            os.chmod(target, 0o755)


def machine(name, projects=("claude-security", "nonfiction-superpowers", "fetcher", "plain-skill")):
    root = os.path.join(WORK, name)
    for sub in ("home", "cache", "config", "state", "proj"):
        os.makedirs(os.path.join(root, sub))
    for p in projects:
        write_fixture(os.path.join(root, "proj", "pk"), p)
    open(os.path.join(root, "proj", "ks.toml"), "w").write("[dependencies]\n")
    return root


def env_for(root, cols, extra=None):
    env = {
        "HOME": os.path.join(root, "home"),
        "PATH": "/usr/bin:/bin:" + os.path.dirname(CLAUDE) + ":" + os.path.dirname(CODEX),
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "GIT_TERMINAL_PROMPT": "0",
        "KNACKSACK_CACHE_DIR": os.path.join(root, "cache"),
        "KNACKSACK_CONFIG_DIR": os.path.join(root, "config"),
        "KNACKSACK_STATE_DIR": os.path.join(root, "state"),
        "COLUMNS": str(cols),
    }
    env.update(extra or {})
    return {k: v for k, v in env.items() if v is not None}


def render(screen, colour):
    lines = []
    for y in range(screen.lines):
        row = screen.buffer[y]
        text = "".join(row[x].data for x in range(screen.columns)).rstrip()
        if not text:
            lines.append("")
            continue
        if not colour:
            lines.append(text)
            continue
        out, last = [], None
        for x in range(len(text)):
            ch = row[x]
            style = (ch.fg, ch.bold, ch.italics)
            if style != last:
                codes = ["0"]
                if ch.bold:
                    codes.append("1")
                if ch.italics:
                    codes.append("2")
                if ch.fg in SGR_FG:
                    codes.append(str(SGR_FG[ch.fg]))
                out.append("\x1b[" + ";".join(codes) + "m")
                last = style
            out.append(ch.data)
        out.append("\x1b[0m")
        lines.append("".join(out))
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(lines) + "\n"


def run(name, root, cols, args, steps, rows=40, extra=None, cwd="proj"):
    """steps: list of (wait_for_text, keys_to_send, snapshot_name or None)."""
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    print("HOME=" + os.path.join(root, "home"), file=sys.stderr)
    proc = subprocess.Popen(
        [KS] + args,
        stdin=slave, stdout=slave, stderr=slave,
        env=env_for(root, cols, extra), cwd=os.path.join(root, cwd), close_fds=True,
        start_new_session=True,
    )
    os.close(slave)
    screen = DimScreen(cols, rows)
    stream = pyte.ByteStream(screen)
    seen = b""

    def pump(timeout):
        nonlocal seen
        end = time.time() + timeout
        while time.time() < end:
            ready, _, _ = select.select([master], [], [], 0.1)
            if ready:
                try:
                    chunk = os.read(master, 4096)
                except OSError:
                    return False
                if not chunk:
                    return False
                seen += chunk
                stream.feed(chunk)
            elif proc.poll() is not None:
                return False
        return True

    def snap(label):
        # Stop before the cursor row is lost: dump what a person sees now.
        open(os.path.join(OUT, f"{name}-{label}.ansi"), "w").write(render(screen, True))
        open(os.path.join(OUT, f"{name}-{label}.txt"), "w").write(render(screen, False))

    for wait, keys, label in steps:
        deadline = time.time() + 90
        while wait and wait.encode() not in seen.split(b"\x1b[2J")[-1] and time.time() < deadline:
            if not pump(0.3):
                break
        pump(0.4)
        if label:
            snap(label)
        if keys:
            try:
                os.write(master, keys.encode())
            except OSError:
                pass
            seen = b""
    pump(3)
    try:
        proc.wait(timeout=30)
    except subprocess.TimeoutExpired:
        proc.kill()
    pump(0.5)
    snap("end")
    open(os.path.join(OUT, f"{name}-end.exit"), "w").write(str(proc.returncode))
    os.close(master)
    return proc.returncode


# On a UTF-8 terminal a question takes one keypress, so a person types `y`, `n` or `c` with no
# Enter. The TERM=dumb and LANG=C runs below read a line and still send Enter.
UP, DOWN, ENTER, ESC, SPACE = "\x1b[A", "\x1b[B", "\r", "\x1b", " "

for cols in (80, 100):
    m = machine(f"review{cols}")
    run(f"review-claude-security-{cols}", m, cols, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
        [("choose parts to leave out", "n", "prompt")])
    m = machine(f"declared{cols}")
    run(f"review-nonfiction-{cols}", m, cols, ["add", "nonfiction-superpowers", "--path", "pk/nonfiction-superpowers", "--agent", "claude"],
        [("no, install nothing", "n", "prompt")])
    m = machine(f"fetch{cols}")
    run(f"review-fetcher-{cols}", m, cols, ["add", "fetcher", "--path", "pk/fetcher", "--agent", "claude"],
        [("choose parts to leave out", "n", "prompt")])

# The checkbox picker, step by step.
m = machine("picker")
run("picker-80", m, 80, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
    [("choose parts to leave out", "c", "1-question"),
     ("Space", DOWN, "2-picker"),
     (None, SPACE, "3-moved"),
     (None, SPACE + DOWN + SPACE, "4-one-cleared"),
     (None, ESC, "5-escaped"),
     (None, "n", "6-answered")],
    rows=40)
# Leave out parts, confirm the Left out list, then install the rest.
m = machine("picker-apply")
run("picker-apply-80", m, 80, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
    [("choose parts to leave out", "c", None),
     ("Space", SPACE, "1-one-cleared"),
     (None, ENTER, "2-left-out"),
     (None, "y", "3-installed")],
    rows=40)
# A narrow terminal and a screen reader (TERM=dumb) use the line picker.
m = machine("dumb")
run("picker-dumb-80", m, 80, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
    [("choose parts to leave out", "c\r", None),
     ("Leave out? [y/N]", "y\r", "1-line-picker"),
     (None, "n\r\n\n\n\n\n\n", "2-after"),
     (None, "n\r", None)],
    extra={"TERM": "dumb"}, rows=60)
m = machine("narrow")
run("review-claude-security-60", m, 60, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
    [("choose parts to leave out", "n", "prompt")])
m = machine("nocolor")
run("review-nonfiction-nocolor-80", m, 80, ["add", "nonfiction-superpowers", "--path", "pk/nonfiction-superpowers", "--agent", "claude"],
    [("no, install nothing", "n", "prompt")], extra={"NO_COLOR": "1"})
m = machine("ascii")
run("review-nonfiction-ascii-80", m, 80, ["add", "nonfiction-superpowers", "--path", "pk/nonfiction-superpowers", "--agent", "claude"],
    [("no, install nothing", "y\r", "prompt")], extra={"LANG": "C", "TERM": "xterm"})

# Install, then the status screens of a no-op sync and lock, and the lock-elsewhere screen.
m = machine("install")
run("add-install-80", m, 80, ["add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"],
    [("choose parts to leave out", "y", None)])
run("add-two-80", m, 80, ["add", "nonfiction-superpowers", "--path", "pk/nonfiction-superpowers", "--agent", "claude"],
    [("no, install nothing", "y", None)])
run("sync-noop-80", m, 80, ["sync"], [])
run("lock-80", m, 80, ["lock"], [])
other = os.path.join(WORK, "other")
shutil.copytree(m, other, symlinks=True)
shutil.rmtree(os.path.join(other, "proj", ".claude"), ignore_errors=True)
for sub in ("home", "state", "cache"):
    shutil.rmtree(os.path.join(other, sub))
    os.makedirs(os.path.join(other, sub))
run("lock-elsewhere-80", other, 80, ["sync"], [("no, install nothing", "n", "prompt")])
run("lock-elsewhere-verbose-80", other, 80, ["sync", "-v"], [("no, install nothing", "n", "prompt")])

# Same machine, installed and locked, but its local approvals record is gone: the compact screen.
compact = m
for dirpath, _, files in os.walk(os.path.join(compact, "state")):
    for f in files:
        if f == "local-approvals.json":
            os.remove(os.path.join(dirpath, f))
run("lock-compact-80", compact, 80, ["add", "plain-skill", "--path", "pk/plain-skill", "--agent", "claude"], [("no, install nothing", "n", "prompt")])

# Unattended: no terminal and no --yes. Compare with an older ks when one is given.
UNATTENDED = {}
for which, binary in (("new", KS), ("old", BASELINE)):
    if binary is None:
        continue
    for label, extra_args in (("human", []), ("json", ["--json"])):
        m = machine(f"unattended-{which}-{label}")
        r = subprocess.run(
            [binary, "add", "claude-security", "--path", "pk/claude-security", "--agent", "claude"] + extra_args,
            stdin=subprocess.DEVNULL, capture_output=True, text=True,
            env=env_for(m, 80), cwd=os.path.join(m, "proj"),
        )
        UNATTENDED[(which, label)] = (r.stdout, r.stderr, r.returncode)
print("scratch:", WORK, file=sys.stderr)


# ---------------------------------------------------------------------------------------
# The transcript. Screens are what a person sees when the command stops at its prompt.
# ---------------------------------------------------------------------------------------
def screen(name):
    with open(os.path.join(OUT, name + ".txt")) as handle:
        return handle.read().rstrip("\n")


def block(text):
    return "```text\n" + text + "\n```\n"


def lines_to_question(name):
    """Non-blank lines of a review, from the first line through the last answer line."""
    count = 0
    for line in screen(name).split("\n"):
        if line.strip():
            count += 1
    return count


def trim_to_prompt(name):
    """Drop the tail of the screen after the question block (answer echo and result)."""
    kept = []
    for line in screen(name).split("\n"):
        kept.append(line)
        if line.startswith("  n  no,") or line.startswith("  c  "):
            if line.startswith("  c  "):
                break
    return "\n".join(kept).rstrip("\n")


def review_lines(name):
    kept = trim_to_prompt(name).split("\n")
    return len([line for line in kept if line.strip()])


TODAY = {"claude-security": 55, "nonfiction-superpowers": 8}  # rows on screen through the question at 80 columns, counted from the build before this change on the same fixtures
NOW = {
    "claude-security": review_lines("review-claude-security-80-prompt"),
    "nonfiction-superpowers": review_lines("review-nonfiction-80-prompt"),
}

doc = []
add = doc.append
add("# Prompt redesign transcript\n")
add("<!-- diataxis: reference -->\n")
add(
    "This transcript records the real `ks` binary of this branch on a pseudo terminal under scratch\n"
    "HOMEs. The screens are what a person sees when the command stops at its prompt, taken from a\n"
    "terminal emulator, so progress lines that were overwritten do not appear. The fixture plugins are\n"
    "in `proof/prompt-redesign.py`. Regenerate it with the command in that file.\n"
)
add("## Result\n")
add("Rows on screen that a person reads before the first answer, at 80 columns (the old prompt printed\nlong lines and the terminal wrapped them):\n")
add("| Plugin | Before | Now |\n|---|---|---|")
add(f"| claude-security (9 hooks, 1 module) | {TODAY['claude-security']} | {NOW['claude-security']} |")
add(f"| nonfiction-superpowers (1 hook) | {TODAY['nonfiction-superpowers']} | {NOW['nonfiction-superpowers']} |\n")
add(
    "The many-hook plugin is shorter and no two blocks repeat. The one-hook plugin is longer, because\n"
    "the review now says what the hook can do and that `ks` cannot verify the code. The earlier prompt\n"
    "said neither.\n"
)
add("## What read badly, and what changed\n")
add(
    "Before this change:\n\n"
    "- Every hook got its own numbered block with the same warning, so nine hooks meant nine near\n"
    "  identical blocks. Readers pressed `y` without reading.\n"
    "- The warning for undeclared code was the same sentence for every plugin and did not say what any\n"
    "  hook could actually do.\n"
    "- Skipping a part sat behind a letter in `[y/N/s]` and led to a second numbered question.\n"
    "\n"
    "Changed: hooks are grouped by script, each script lists what it can do to the agent in plain words\n"
    "in two tiers (bold yellow for the strongest, plain for the rest), the question has stacked `y`, `n`\n"
    "and `c` lines with `n` as the default, and `c` opens a checkbox picker.\n"
    "\n"
    "Found while reading the real output of the finished build:\n"
    "\n"
    "- MCP server, language server and module commands, and script arguments, were visible only with\n"
    "  `-v`. The independent review caught this. They now show by default, and unpinned launchers\n"
    "  (`npx`, `uvx` and similar without a version pin or with `@latest`) and remote MCP servers get a\n"
    "  bold yellow line. See the fetcher screen below.\n"
    "- The pointer `ks info <name> -v` was false, because `ks info` never printed capability words. It\n"
    "  now says `run again with -v`, and `-v` expands the compact lock screen.\n"
    "- A remote MCP server address printed twice, once in the warning and once as `connects to`. The\n"
    "  warning no longer repeats it.\n"
    "- The compact lock screen did not appear where first expected. A project copied to a new path is a\n"
    "  new scope, so `ks` shows the full review. The compact screen appears only when this machine\n"
    "  already owns the package and its own approval record is missing. It offers yes or no and no\n"
    "  picker, because the picker writes exclusions into the shared `ks.toml`.\n"
    "- Adoption: a matching native copy that is disabled, or a Codex copy with hooks, now gets its own\n"
    "  default No question, and the group question names the packages.\n"
    "- The capture harness needed a window size. A pseudo terminal with no size correctly falls back to\n"
    "  the line picker, because a frame cannot be drawn.\n"
    "- Screen check of the screenshots: the key a person pressed was echoed on its own line before the\n"
    "  answered line. On a UTF-8 terminal a question now takes one keypress with no echo and the\n"
    "  question is replaced by the answered line. `TERM=dumb`, a non-UTF-8 locale and a terminal\n"
    "  without raw mode still read a line.\n"
    "- A module was described twice, once as what it can do and once as `loads <file> into Claude\n"
    "  Code`. The second line now shows only with `-v`.\n"
    "- Picker rows named the event and script first, which did not read like the review above them.\n"
    "  Each row now leads with what the part can do and puts the event and script after it, dimmed.\n"
    "  One row still stands for one event, because leaving out `hook:<event>` removes it from every\n"
    "  script. All rows use the same one-line or two-line layout.\n"
    "- An empty powers declaration read `not declared` in the review and `needs no powers` in\n"
    "  `ks info`. Both now say `The publisher declares nothing.`\n"
    "- Declining the compact lock screen pointed at a picker it does not have. It now names\n"
    "  `ks add <package> --without <part>` and `without = [...]` in `ks.toml`.\n"
)
add("## A plugin with many hooks\n")
add("80 columns, colour as on a terminal; the colours are in the screenshots.\n")
add(block(trim_to_prompt("review-claude-security-80-prompt")))
add("100 columns:\n")
add(block(trim_to_prompt("review-claude-security-100-prompt")))
add("60 columns:\n")
add(block(trim_to_prompt("review-claude-security-60-prompt")))
add("## A plugin whose publisher declared its powers\n")
add(block(trim_to_prompt("review-nonfiction-80-prompt")))
add("With `NO_COLOR=1` the words carry the meaning:\n")
add(block(trim_to_prompt("review-nonfiction-nocolor-80-prompt")))
add("On a non UTF-8 locale the answered line has no check mark:\n")
add(block("\n".join(screen("review-nonfiction-ascii-80-end").split("\n")[-6:])))
add("## Unpinned launchers, remote servers and script arguments\n")
add(block(trim_to_prompt("review-fetcher-80-prompt")))
add("## Choosing parts with the checkbox picker\n")
add("After `c`, with `Space` on the second row:\n")
add(block("\n".join(screen("picker-80-4-one-cleared").split("\n")[-24:])))
add("Leaving out one hook and confirming the rest:\n")
add(block("\n".join(screen("picker-apply-80-end").split("\n")[-13:])))
add("A screen reader (`TERM=dumb`) gets the line picker:\n")
add(block("\n".join(screen("picker-dumb-80-1-line-picker").split("\n")[-12:])))
add("## After an install\n")
add(block("\n".join(screen("add-install-80-end").split("\n")[-6:])))
add(block("\n".join(screen("add-two-80-end").split("\n")[-6:])))
add(block(screen("sync-noop-80-end")))
add(block(screen("lock-80-end")))
add("## The lock approves, this machine has not\n")
add("A teammate's machine that has never installed the package gets the full review:\n")
add(block(trim_to_prompt("lock-elsewhere-80-prompt").split("nonfiction-superpowers")[0].rstrip()))
add(
    "A machine that already owns the packages but lost its approval record gets one compact screen.\n"
    "Every bold line of the strongest tier stays; weaker lines fold into `and N weaker`, and `-v` expands them:\n"
)
add(block(screen("lock-compact-80-prompt")))
add("## Unattended and `--json`\n")
if UNATTENDED:
    new_human, new_json = UNATTENDED[("new", "human")], UNATTENDED[("new", "json")]
    add("Run with no terminal and no `--yes`. Nothing is installed and nothing is prompted.\n")
    add(block("$ ks add claude-security --path pk/claude-security --agent claude < /dev/null\n" + new_human[1].rstrip() + f"\n[exit {new_human[2]}]"))
    add(f"The `--json` document is {len(new_json[0])} bytes on stdout; stderr is the same diagnostic as above.\n")
    if BASELINE:
        same_human = UNATTENDED[("old", "human")] == new_human
        same_json = UNATTENDED[("old", "json")] == new_json
        add(
            f"Compared with the build this branch started from, run in an identical scratch machine: "
            f"human output (stdout, stderr and exit code) {'is identical' if same_human else 'DIFFERS'}, "
            f"`--json` output {'is byte-for-byte identical' if same_json else 'DIFFERS'}.\n"
        )
add("## Real home audit\n")
after = {path: digest(path) for path in REAL_CONFIGS}
leaked = 0
for path in REAL_CONFIGS:
    try:
        text = open(path).read()
    except OSError:
        continue
    leaked += text.count(WORK) + text.count("fetcher@") + text.count("pk/claude-security")
add(
    "Every `ks` run used `HOME` set to a scratch directory, a scratch cache, state and config folder.\n"
    f"Occurrences of the scratch path or the fixture plugin names in the real `~/.claude/settings.json`\n"
    f"and `~/.codex/config.toml`: {leaked}.\n"
)
for path in REAL_CONFIGS:
    same = BEFORE[path] == after[path]
    add(f"- `{path.replace(REAL_HOME, '~')}` hash {'unchanged' if same else 'changed'} during the run ({BEFORE[path]} then {after[path]}).")
add(
    "\nA changed hash means another process wrote the file while this ran, for example a running agent\n"
    "session. Check the count above to rule out this script.\n"
)
sys.stdout.write("\n".join(doc))
sys.stderr.write("screens: " + OUT + "\n")
