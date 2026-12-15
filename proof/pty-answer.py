#!/usr/bin/env python3
"""Run a command on a pseudo terminal and answer its [y/N] prompt.

usage: pty-answer.py <answer> <command> [args...]

The command sees a terminal on stdin, stdout and stderr, so a prompt that is
shown only to people appears. The answer is typed once the prompt text shows.
Everything the command prints goes to stdout; the exit status is the command's.
"""
import os
import pty
import select
import sys

answer, argv = sys.argv[1], sys.argv[2:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(argv[0], argv)
sent = False
buffer = b""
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
    if not sent and b"[y/N]" in buffer:
        os.write(fd, (answer + "\n").encode())
        sent = True
_, status = os.waitpid(pid, 0)
print(f"[exit {os.waitstatus_to_exitcode(status)}]")
sys.exit(os.waitstatus_to_exitcode(status))
