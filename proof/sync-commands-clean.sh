#!/bin/sh
# Replace machine paths and per-user identifiers in the real-home audit.
home=${REAL_HOME:-$HOME}
repo=${CLEAN_REPO:-}
# shellcheck disable=SC2016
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
if text.startswith("# Sandbox launch transcript\n"):
    notes = re.findall(
        r"^(?:Latency recording on .+ after waiting fifteen minutes for a load of 8 or lower\."
        r"|The one-minute load on .+ stayed above 20 throughout that wait .+\.)$",
        text, flags=re.MULTILINE)
    if notes:
        text = text.replace("<!-- diataxis: reference -->\n",
                            "<!-- diataxis: reference -->\n\n" + "\n".join(notes) + "\n", 1)
    # Keep the individual hook outcomes and omit their duplicate summary and
    # the unrelated components listed by the agent probe.
    text = re.sub(r"^(?:session result: terminal_reason=|plugins: |skills: |commands: |agents: |hook events: ).*\n",
                  "", text, flags=re.MULTILINE)
    text = re.sub(r"^(\[exit -?\d+\])\n(\[real-home audit: .+\])$", r"\1 \2",
                  text, flags=re.MULTILINE)
    sections = re.split(r"(?m)(?=^## )", text)
    for index, section in enumerate(sections):
        # Preserve spacing in the plain trust review, info, and why output.
        if section.startswith(("## Darwin load probe", "## Darwin sandbox disabled")):
            continue
        sections[index] = re.sub(
            r"(^```text\n)(.*?)(^```$)",
            lambda match: match[1] + re.sub(r"(?m)^[ \t]*\n", "", match[2]) + match[3],
            section, flags=re.MULTILINE | re.DOTALL)
    text = "".join(sections)
    text = re.sub(r"^    \"(?:cenc|ctyp|hpky|issu|labl|skid|snbr|subj)\".*\n",
                  "", text, flags=re.MULTILINE)
    text = re.sub(r"[ \t]+$", "", text, flags=re.MULTILINE)
sys.stdout.write(text)
' "$home" "$repo"
