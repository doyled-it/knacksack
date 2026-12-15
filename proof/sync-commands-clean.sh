#!/bin/sh
# Replace machine paths and per-user identifiers in the real-home audit.
home=${REAL_HOME:-$HOME}
repo=${CLEAN_REPO:-}
python3 -I -c '
import re, sys
home = sys.argv[1]
repo = sys.argv[2]
text = sys.stdin.read()
if repo:
    text = text.replace(repo, "<repo>")
text = re.sub(r"(?:/private)?/var/folders/[^/\s]+/[^/\s]+/T/tmp\.[A-Za-z0-9]+", "<scratch>", text)
text = text.replace(home, "<home>")
uuid = re.compile(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", re.IGNORECASE)
text = re.sub(r"^<home>/.*$", lambda match: uuid.sub("<id>", match[0]), text, flags=re.MULTILINE)
sys.stdout.write(text)
' "$home" "$repo"
