#!/usr/bin/env python3
"""Capture plain and boxed code reviews without approving installation.

Run with a person's approval from a build of this branch. Everything runs
under scratch HOMEs. The real agents are on PATH so ks can read their versions.

Usage: uv run --no-project --with pyte python proof/read-code-review.py target/debug/ks
"""

import os
import shutil
from pathlib import Path

from prompt_harness import Session, machine

FIXTURES = Path(__file__).with_name("read-code-fixtures")
END = "\x1b[F"
EXPECTED = {
    "claude-security": "hooks/hooks.sh:2",
    "nonfiction-superpowers": "ks found none of these in the code it read.",
    "fetcher": "It runs a downloaded package",
    "launchers": "`python3`",
}


def capture(title, text):
    print(f"### {title}\n\n```text\n{text.rstrip()}\n```\n")


def review(package, cols, boxed):
    mode = "boxed" if boxed else "plain"
    root = machine(f"{package}-{cols}-{mode}", projects=(package,))
    shutil.copytree(
        FIXTURES / package, Path(root) / "proj" / "pk" / package, dirs_exist_ok=True
    )
    session = Session(
        root,
        cols,
        32 if boxed else 64,
        ["add", package, "--path", f"pk/{package}", "--agent", "claude"],
        extra={"KNACKSACK_NO_FULLSCREEN": None if boxed else "1"},
    )
    session.wait_for("no, install nothing", alt=boxed)
    initial = session.text(boxed)
    capture(f"{mode}, {cols} columns", initial)
    if boxed and EXPECTED[package] not in initial:
        session.send(END)
        initial = session.text(True)
        capture(f"{mode}, {cols} columns, after End", initial)
    session.send("n")
    status = session.finish()
    os.close(session.fd)
    if EXPECTED[package] not in initial:
        raise SystemExit(
            f"{package} at {cols} columns in {mode} mode did not show the expected findings"
        )
    if (
        status != 1
        or session.alt_entered != int(boxed)
        or session.alt_left != int(boxed)
    ):
        raise SystemExit(
            f"{package} at {cols} columns in {mode} mode did not complete the review"
        )


def main():
    print("# Code findings in trust reviews\n")
    print("Each review uses a fresh scratch HOME. The recorded answer is No.\n")
    for package in EXPECTED:
        print(f"## {package}\n")
        for cols in (60, 100):
            for boxed in (False, True):
                review(package, cols, boxed)


if __name__ == "__main__":
    main()
