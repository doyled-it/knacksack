#!/usr/bin/env python3
"""Capture ks info --local, ks why, ks check and their --json output for the code findings.

Run with a person's approval from a build of this branch. Everything runs under scratch HOMEs
with no agent on PATH, so no agent starts. The packages come from proof/read-code-fixtures.

Usage: uv run --no-project --with pyte python proof/read-code-commands.py target/debug/ks
"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from prompt_harness import KS, WORK, machine, write_fixture

FIXTURES = Path(__file__).with_name("read-code-fixtures")
PACKAGES = ("claude-security", "fetcher")


def run(root, cols, args, cwd, extra=None):
    env = {
        "HOME": os.path.join(root, "home"),
        "PATH": "/usr/bin:/bin",
        "TERM": "dumb",
        "LANG": "en_US.UTF-8",
        "COLUMNS": str(cols),
        "NO_COLOR": "1",
        "GIT_TERMINAL_PROMPT": "0",
        "KNACKSACK_CACHE_DIR": os.path.join(root, "cache"),
        "KNACKSACK_CONFIG_DIR": os.path.join(root, "config"),
        "KNACKSACK_STATE_DIR": os.path.join(root, "state"),
    }
    env.update(extra or {})
    return subprocess.run([KS, *args], cwd=cwd, env=env, capture_output=True, text=True)


def capture(title, command, result, tail_from=None):
    out = result.stdout + result.stderr if not result.stdout.strip().startswith("{") else result.stdout
    if tail_from:
        out = tail_from + out.split(tail_from, 1)[1]
    print(f"### {title}\n\n```text\n$ {command}\n{out.rstrip()}\n```\n")


COUNT = [0]


def project(package, cols):
    COUNT[0] += 1
    root = machine(f"{package}-{cols}-{COUNT[0]}", projects=(package,))
    pk = Path(root) / "proj" / "pk"
    shutil.copytree(FIXTURES / package, pk / package, dirs_exist_ok=True)
    proj = Path(root) / "proj"
    (proj / "ks.toml").write_text(f'[dependencies]\n{package} = {{ path = "pk/{package}" }}\n')
    done = run(root, cols, ["lock"], proj)
    if done.returncode != 0:
        raise SystemExit(f"ks lock failed for {package}: {done.stderr}")
    return root, proj


def main():
    print("# Code findings in ks info, ks why, ks check and JSON\n")
    print("Each command runs on a fresh scratch HOME with no agent on PATH. The package is a fixture")
    print("locked from a folder, so nothing is installed and nothing is fetched.\n")
    for package in PACKAGES:
        print(f"## {package}\n")
        for cols in (60, 100):
            root, proj = project(package, cols)
            for flags in ([], ["-v"]):
                args = ["info", "--local", *flags, package]
                capture(f"ks info --local{' -v' if flags else ''}, {cols} columns", " ".join(["ks", *args[:]]), run(root, cols, args, proj), tail_from="What the code does" if flags else None)
            capture(f"ks why, {cols} columns", f"ks why {package}", run(root, cols, ["why", package], proj))
        root, proj = project(package, 100)
        info = run(root, 100, ["info", "--local", "--json", package], proj)
        doc = json.loads(info.stdout)
        executables = doc["package"]["executables"]
        print(f"### ks info --local --json, first executable of {len(executables)}\n\n```json")
        print(json.dumps(executables[0], indent=2))
        print("```\n")
        why = json.loads(run(root, 100, ["why", "--json", package], proj).stdout)
        print(f"### ks why --json, keys and first executable\n\n```json")
        print(json.dumps({"keys": sorted(why), "executables[0]": why["executables"][0]}, indent=2))
        print("```\n")
    for package in PACKAGES[:1]:
        root = machine(f"check-{package}", projects=(package,))
        plugin = Path(root) / "proj" / "pk" / package
        shutil.copytree(FIXTURES / package, plugin, dirs_exist_ok=True)
        (plugin / "ks.toml").write_text(f'[package]\nname = "{package}"\nversion = "0.13.1"\n')
        for cols in (60, 100):
            capture(f"ks check in the plugin folder, {cols} columns", "ks check", run(root, cols, ["check"], plugin))
        capture("ks check -v in the plugin folder, 100 columns", "ks check -v", run(root, 100, ["check", "-v"], plugin), tail_from=None)
        checked = json.loads(run(root, 100, ["check", "--json"], plugin).stdout)
        print("### ks check --json, keys and first code entry\n\n```json")
        print(json.dumps({"keys": sorted(checked), "code[0]": checked["code"][0]}, indent=2))
        print("```\n")


if __name__ == "__main__":
    main()
