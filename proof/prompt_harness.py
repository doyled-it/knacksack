"""Shared pseudo terminal harness for the prompt proof scripts: fixtures, scratch machines and a
terminal emulator driver. Import it from a script in proof/; it reads the first argument as the ks binary.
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
        "KNACKSACK_NO_FULLSCREEN": "1",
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


