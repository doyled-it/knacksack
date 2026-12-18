#!/usr/bin/env python3
"""Run a command on a pseudo terminal and answer its install prompts.

usage: pty-answer.py <answer[;answer...]> <command> [args...]

Answers are `y`, `n` or `c`. Each confirmation or picker prompt gets the
next answer once its text appears. The last answer repeats for later prompts.
The command sees a terminal on stdin, stdout and stderr. Everything the command
prints goes to stdout, and the exit status is the command's.
"""
import os
import pty
import re
import select
import sys

answers = [item.partition(":") for item in sys.argv[1].split(";")]
argv = sys.argv[2:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(argv[0], argv)
answered = 0
numbers = ""
buffer = b""
prompt = re.compile(
    rb"\[y/N(?:/s)?\]|\(default, same as Enter\)"
)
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
        answer, _, picked = answers[min(answered, len(answers) - 1)]
        os.write(fd, (answer + "\n").encode())
        numbers = picked
        answered += 1
    if numbers and b"Skip which? (numbers, for example 1,3) " in buffer:
        os.write(fd, (numbers + "\n").encode())
        numbers = ""
_, status = os.waitpid(pid, 0)
print(f"[exit {os.waitstatus_to_exitcode(status)}]")
sys.exit(os.waitstatus_to_exitcode(status))
