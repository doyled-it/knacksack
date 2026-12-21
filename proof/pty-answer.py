#!/usr/bin/env python3
"""Run a command on a pseudo terminal and answer its install prompts.

usage: pty-answer.py <answer[;answer...]> <command> [args...]

Answers are `y`, `n` or `c`. Each confirmation or line-picker prompt gets the
next answer once its text appears. The last answer repeats for later prompts.
For example, `c;y;n;y` leaves out the first of two groups and confirms the rest.
The command sees a terminal on stdin, stdout and stderr. TERM=dumb selects the
line picker. Set KNACKSACK_TEST_PTY_ROWS to exercise a short xterm instead.
Set KNACKSACK_TEST_PTY_SIGNAL and KNACKSACK_TEST_PTY_STAGE to interrupt a
screen, question, picker or line prompt and check terminal settings and signal status.
Everything the command prints goes to stdout, with its exit status.
"""

import fcntl
import os
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import termios
import time


def interrupt(argv, signum, stage):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    settings = termios.tcgetattr(slave)
    env = dict(os.environ, TERM="xterm", LC_ALL="C.UTF-8")
    if stage != "screen":
        env["KNACKSACK_NO_FULLSCREEN"] = "1"
    child = subprocess.Popen(argv, stdin=slave, stdout=slave, stderr=slave, env=env)
    output = bytearray()
    deadline = time.monotonic() + 120

    def wait_for(marker):
        while marker not in output:
            remaining = deadline - time.monotonic()
            assert remaining > 0, f"missing {marker!r} in {output!r}"
            ready, _, _ = select.select([master], [], [], remaining)
            assert ready, f"missing {marker!r} in {output!r}"
            output.extend(os.read(master, 4096))

    try:
        expected = signum
        if stage == "screen":
            wait_for(b"Decision")
        else:
            wait_for(b"(default, same as Enter)")
            if stage in ("picker", "line"):
                if stage == "line":
                    fcntl.ioctl(
                        slave, termios.TIOCSWINSZ, struct.pack("HHHH", 5, 80, 0, 0)
                    )
                os.write(master, b"c")
                wait_for(
                    b"Leave out? [y/N]"
                    if stage == "line"
                    else b"Installing everything."
                )
        assert bool(termios.tcgetattr(slave)[3] & termios.ICANON) == (stage == "line")
        if stage == "order":
            os.write(master, b"x")
            expected = signal.SIGHUP
        else:
            os.kill(child.pid, signum)
        if stage == "repeat":
            wait_for(b"ready for second signal")
            assert termios.tcgetattr(slave) == settings, (
                "terminal settings were not restored"
            )
            expected = signal.SIGHUP
            os.kill(child.pid, expected)
        status = child.wait(timeout=30)
        while select.select([master], [], [], 0)[0]:
            output.extend(os.read(master, 4096))
        assert status == -expected, f"exit status {status}"
        decline = output.find(b"installation declined")
        if stage == "screen":
            assert b"\x1b[?1049l" in output, "alternate screen was left active"
            assert output.index(b"\x1b[?1049l") < decline, (
                "declined in the alternate screen"
            )
        if stage in ("screen", "picker"):
            assert b"\x1b[?25h" in output, "cursor stayed hidden"
            assert output.index(b"\x1b[?25h") < decline, (
                "declined with the cursor hidden"
            )
        assert termios.tcgetattr(slave) == settings, (
            "terminal settings were not restored"
        )
        if stage != "line":
            assert output.count(b"installation declined") == 1, "expected one decline"
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        os.close(slave)
        os.close(master)
        print(output.decode("utf-8", "replace").replace("\r\n", "\n"), end="")


answers = sys.argv[1].split(";")
argv = sys.argv[2:]
if name := os.environ.get("KNACKSACK_TEST_PTY_SIGNAL"):
    interrupt(argv, signal.Signals[name], os.environ["KNACKSACK_TEST_PTY_STAGE"])
    sys.exit(0)
pid, fd = pty.fork()
if pid == 0:
    term = "dumb"
    if rows := os.environ.get("KNACKSACK_TEST_PTY_ROWS"):
        size = struct.pack("HHHH", int(rows), 80, 0, 0)
        fcntl.ioctl(0, termios.TIOCSWINSZ, size)
        term = "xterm"
    settings = termios.tcgetattr(0)
    settings[3] &= ~termios.ECHO
    termios.tcsetattr(0, termios.TCSANOW, settings)
    os.execvpe(argv[0], argv, dict(os.environ, TERM=term))
answered = 0
buffer = b""
prompt = re.compile(rb"\[y/N\]|\(default, same as Enter\)")
while True:
    ready, _, _ = select.select([fd], [], [], 120)
    if not ready:
        os.kill(pid, 9)
        print("[timed out]")
        sys.exit(124)
    try:
        chunk = os.read(fd, 4096)
    except OSError:
        break
    if not chunk:
        break
    sys.stdout.write(chunk.decode("utf-8", "replace").replace("\r\n", "\n"))
    sys.stdout.flush()
    buffer += chunk
    if b"Hooks need review" in buffer:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
        sys.exit(125)
    while len(prompt.findall(buffer)) > answered:
        answer = answers[min(answered, len(answers) - 1)]
        os.write(fd, (answer + "\n").encode())
        answered += 1
_, status = os.waitpid(pid, 0)
print(f"[exit {os.waitstatus_to_exitcode(status)}]")
sys.exit(os.waitstatus_to_exitcode(status))
