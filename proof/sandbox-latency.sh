#!/bin/sh
# Measure paired launches on macOS and Linux with the same release-binary harness.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
exec python3 -I - "${1:-$repo/target/release/ks}" "${2:-100}" <<'PY'
import base64
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

binary = str(Path(sys.argv[1]).resolve(strict=True))
runs = int(sys.argv[2])
if runs < 1:
    raise SystemExit("launch count must be positive")

def encode(hosts):
    raw = json.dumps({"fs": {"read": [], "write": []}, "net": hosts, "env": [], "exec": []})
    return base64.urlsafe_b64encode(raw.encode()).decode().rstrip("=")

def uptime():
    print(subprocess.check_output(["uptime"], text=True).strip().split(" up ", 1)[-1])
    load = os.getloadavg()[0]
    if load > 4:
        print(f"One-minute load exceeds 4 ({load:.2f}).")
    return load

def wait_for_load():
    print("Load before recording:", flush=True)
    load = uptime()
    lowest = load
    for minute in range(1, 16):
        if load <= 8:
            break
        print(f"One-minute load is above 8. Waiting one minute ({minute}/15).", flush=True)
        time.sleep(60)
        load = uptime()
        lowest = min(lowest, load)
    if load > 8:
        platform = "macOS" if sys.platform == "darwin" else "Linux"
        print(f"Latency recording on {platform} started at a one-minute load of "
              f"{load:.2f} after waiting fifteen minutes for a load of 8 or lower.")
        if lowest > 20:
            print(f"The one-minute load on {platform} stayed above 20 throughout that wait "
                  f"(lowest observed load {lowest:.2f}).")

def launch(command):
    start = time.monotonic_ns()
    # Like the agent launch, give the child a pipe. A file outside the grants
    # can fail a runtime's descriptor checks before the program starts.
    subprocess.run(command, cwd=plugin, env=env, input=b'{}\n',
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True, timeout=30)
    return (time.monotonic_ns() - start) / 1_000_000

def measure(label, command, hosts):
    wrapped = [binary, "exec", "--powers", encode(hosts), "--part", f"latency:{label}", "--", *command]
    direct_times, wrapped_times, added = [], [], []
    for index in range(runs):
        try:
            if index % 2 == 0:
                direct, sandboxed = launch(command), launch(wrapped)
            else:
                sandboxed, direct = launch(wrapped), launch(command)
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError) as error:
            if getattr(error, "stderr", None):
                print(error.stderr.decode(errors="replace").rstrip())
            print(f"{label}: incomplete at pair {index + 1}/{runs}: {error}", flush=True)
            return False
        direct_times.append(direct)
        wrapped_times.append(sandboxed)
        added.append(sandboxed - direct)
    median = statistics.median(added)
    p90 = sorted(added)[math.ceil(runs * 0.9) - 1]
    target = "pass" if median < 50 else "MISS"
    print(f"{label:12} {statistics.median(direct_times):8.3f} "
          f"{statistics.median(wrapped_times):8.3f} {median:8.3f} "
          f"{p90:8.3f} {max(added):8.3f}  {target}", flush=True)
    return True

cases = [
    ("true", ["/usr/bin/true"], []),
    ("sh-hook", ["/bin/sh", "-c", "true"], []),
    ("node", [shutil.which("node"), "-e", "0"], []),
    ("python3", [shutil.which("python3"), "-c", "pass"], []),
    ("sh-with-net", ["/bin/sh", "-c", "true"], ["localhost"]),
]
with tempfile.TemporaryDirectory(prefix="latency.", dir=os.environ.get("SCRATCH")) as scratch:
    home = Path(scratch, "home")
    plugin = Path(scratch, "plugin")
    home.mkdir()
    plugin.mkdir()
    env = {"HOME": str(home), "PATH": os.environ["PATH"],
           "KNACKSACK_STATE_DIR": str(Path(scratch, "state")),
           "KNACKSACK_CACHE_DIR": str(Path(scratch, "cache")), "PLUGIN_ROOT": str(plugin)}
    wait_for_load()
    print(f"{runs} pairs per case, alternating which launch runs first. Times in ms.")
    completed = set()
    for attempt in range(1, 4):
        print(f"Run {attempt}", flush=True)
        before = uptime()
        print("Program        Direct   Wrapped    Added      p90      Max  Under 50 ms")
        for label, command, hosts in cases:
            if command[0] is None:
                print(f"{label}: NOT DONE (program unavailable)")
            elif measure(label, command, hosts):
                completed.add(label)
        after = uptime()
        if max(before, after) <= 4 and len(completed) == len(cases):
            break
        if attempt < 3:
            print("Waiting 10 seconds before retry.", flush=True)
            time.sleep(10)
    sys.exit(0 if len(completed) == len(cases) else 1)
PY
