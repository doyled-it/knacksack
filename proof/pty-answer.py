#!/usr/bin/env python3
"""Run a command on a pseudo terminal and answer its install prompts.

usage: pty-answer.py <answer[;answer...]> <command> [args...]

Answers are `y`, `n` or `c`. Each confirmation or line-picker prompt gets the
next answer once its text appears. The last answer repeats for later prompts.
For example, `c;y;n;y` leaves out the first of two groups and confirms the rest.
The command sees a terminal on stdin, stdout and stderr. TERM=dumb selects the
line picker. Set KNACKSACK_TEST_PTY_ROWS to exercise a short xterm instead.
Everything the command prints goes to stdout, with its exit status.
"""
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios

answers = sys.argv[1].split(";")
argv = sys.argv[2:]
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
