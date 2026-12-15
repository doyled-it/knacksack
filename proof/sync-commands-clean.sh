#!/bin/sh
# Replace the scratch homes, the real home and the repository path in a
# recorded transcript with placeholders, so the committed copy has no machine paths.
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
sys.stdout.write(text)
' "$home" "$repo"
