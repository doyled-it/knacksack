#!/bin/sh
# Stand-in for `knacksack exec` on macOS: run a command inside a Seatbelt profile.
#
# usage: ks-exec [--write PATH]... [--deny-read PATH]... -- COMMAND [ARGS...]
#
# Files: reads allowed everywhere except --deny-read paths; writes allowed only
# under --write paths and /dev/null, /dev/tty. Network: denied. Processes may start.
# stdin, stdout, stderr and the exit status pass through unchanged (sandbox-exec execs the command).
# On Linux the same contract needs bubblewrap (--ro-bind / /, --bind per --write
# path, --unshare-net) or Landlock; the proof does not run that.
profile='(version 1)
(deny default)
(allow process*)
(allow signal (target self))
(allow sysctl-read)
(allow mach-lookup)
(allow ipc-posix-shm)
(allow file-read*)
(allow file-write* (literal "/dev/null") (literal "/dev/tty") (literal "/dev/dtracehelper"))
(deny network*)'
while [ $# -gt 0 ]; do
  case "$1" in
    --write) p=$(cd "$(dirname "$2")" 2>/dev/null && pwd -P)/$(basename "$2"); profile="$profile
(allow file-write* (subpath \"$p\"))"; shift 2 ;;
    --deny-read) profile="$profile
(deny file-read* (subpath \"$2\"))"; shift 2 ;;
    --) shift; break ;;
    *) echo "ks-exec: unknown option $1" >&2; exit 64 ;;
  esac
done
[ $# -gt 0 ] || { echo "ks-exec: no command" >&2; exit 64; }
exec sandbox-exec -p "$profile" "$@"
