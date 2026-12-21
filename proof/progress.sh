#!/bin/sh
# Run the release binary with only stderr attached to a pseudo-terminal.
set -eu
PROOF_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
KS=${KS:-"$PROOF_DIR/../target/release/ks"}
[ -x "$KS" ] || { echo "Build with cargo build --release --locked first" >&2; exit 1; }
scratch_init
trap 'home_check' EXIT
config="$SCRATCH/config"
state="$SCRATCH/state"
mkdir -p "$config/pkg" "$state/commands/global"
printf "[dependencies]\nroadmap = { path = 'pkg' }\n" > "$config/ks.toml"
printf "[package]\nname = 'roadmap'\n" > "$config/pkg/ks.toml"

PATH=/usr/bin:/bin AGENT_ENV="TERM=xterm COLUMNS=80 KNACKSACK_CONFIG_DIR=$config KNACKSACK_STATE_DIR=$state KNACKSACK_CACHE_DIR=$SCRATCH/cache" \
  agent python3 - "$KS" <<'PY'
import errno
from bisect import bisect_right
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import subprocess
import sys
import time

lock_path = Path(os.environ["KNACKSACK_STATE_DIR"]) / "commands/global/scope.lock"
erase = b"\r\x1b[2K"
dim = b"\x1b[2m"
reset = b"\x1b[0m"
style = re.compile(rb"\x1b\[[0-9;]*m")


def run(*args, hold_for=0, terminal="xterm", expected_code=0, reply=None, columns="80",
        no_color=""):
    print("$ ks " + " ".join(args), flush=True)
    master, slave = pty.openpty()
    with lock_path.open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        started = time.monotonic()
        release_at = started + (8 if hold_for else 0)
        with subprocess.Popen(
            [sys.argv[1], *args],
            cwd=os.environ["HOME"],
            env=dict(os.environ, TERM=terminal, COLUMNS=columns, NO_COLOR=no_color),
            stdin=slave if reply else subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=slave,
        ) as child:
            os.close(slave)
            chunks = []
            captured = bytearray()
            while True:
                now = time.monotonic()
                if now >= release_at:
                    fcntl.flock(lock, fcntl.LOCK_UN)
                if now - started > 15:
                    child.kill()
                    raise RuntimeError("command exceeded 15 seconds")
                if not select.select([master], [], [], 0.05)[0]:
                    if child.poll() is not None:
                        break
                    continue
                try:
                    data = os.read(master, 8192)
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    break
                if not data:
                    break
                now = time.monotonic()
                if hold_for and not chunks:
                    release_at = min(release_at, now + hold_for)
                chunks.append((now - started, data))
                captured.extend(data)
                if reply and reply[0] in captured:
                    os.write(master, reply[1])
                    reply = None
            os.close(master)
            stdout = child.communicate()[0]
            assert child.returncode == expected_code, (child.returncode, chunks)

    stderr = bytes(captured)
    offsets = []
    offset = 0
    for _, data in chunks:
        offsets.append(offset)
        offset += len(data)
    for frame in re.finditer(rb"(?:\r\x1b\[2K)?[^\r\n]+|\r\x1b\[2K", stderr):
        elapsed, _ = chunks[bisect_right(offsets, frame.start()) - 1]
        data = frame.group().replace(erase, b"<erase> ")
        line = style.sub(b"", data).decode().rstrip()
        print(f"{elapsed:5.2f}s stderr  {line}")
    return stderr, stdout


for verb, status in [("lock", b"Locked"), ("sync", b"Resolved")]:
    stderr, stdout = run(verb, "-g", hold_for=2.8)
    assert not stdout
    assert dim in stderr and re.search(rb"  1\.\ds" + re.escape(reset), stderr) and re.search(rb"  2\.\ds" + re.escape(reset), stderr), stderr
    final = stderr.rsplit(erase, 1)[1]
    assert status in final and dim + b"  " not in final, final

stderr, _ = run("lock", "-g", terminal="dumb")
assert b"Waiting for scope  0.0s" in stderr and b"\x1b" not in stderr, stderr

print("Restrict progress to 17 columns with COLUMNS=18")
stderr, _ = run("lock", "-g", columns="18")
frames = re.findall(rb"\x1b\[2m([^\r\n]*?)\x1b\[0m", stderr)
assert frames and all(len(frame) <= 17 for frame in frames), stderr

stderr, stdout = run("lock", "-g", "--quiet")
assert not stderr and not stdout
stderr, stdout = run("lock", "-g", "--json")
assert not stderr and json.loads(stdout)["status"] == "ok"

Path(os.environ["KNACKSACK_CONFIG_DIR"], "ks.toml").write_text("invalid!\n")
stderr, stdout = run("lock", "-g", expected_code=1)
assert not stdout and b"error:" in style.sub(b"", stderr.rsplit(erase, 1)[1]), stderr

config = Path(os.environ["KNACKSACK_CONFIG_DIR"])
config.joinpath("ks.toml").write_text("[dependencies]\nroadmap = { path = 'pkg' }\n")
config.joinpath("pkg/ks.toml").write_text("[package]\nname = 'roadmap'\nversion = '1.0.0'\n")
hooks = config / "pkg/hooks"
hooks.mkdir()
hooks.joinpath("hooks.json").write_text(json.dumps({
    "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "echo fixture"}]}]},
}))
# A stand-in answers the version probe. The fixture PATH contains no real agent.
bin_dir = Path(os.environ["HOME"], "bin")
bin_dir.mkdir(exist_ok=True)
version_probe = bin_dir / "claude"
if not version_probe.exists():
    version_probe.symlink_to(shutil.which("true"))
os.environ["PATH"] = str(bin_dir) + os.pathsep + os.environ["PATH"]
print("Decline a trust prompt")
prompt = b"Let roadmap run this code?"
stderr, stdout = run("sync", "-g", hold_for=0.4, expected_code=1, reply=(prompt, b"n\n"))
before_prompt, shown, _ = stderr.partition(prompt)
assert not stdout and shown and erase in before_prompt, stderr
assert not before_prompt.rsplit(erase, 1)[1].startswith(dim), stderr

print("PASS: timed redraws, clean output boundaries, trust prompt, plain terminal, quiet and JSON")
PY
