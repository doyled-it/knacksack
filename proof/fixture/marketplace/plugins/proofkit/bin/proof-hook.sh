#!/bin/sh
# Records that the hook ran, then prints a JSON object so the agent has valid output.
log="${PROOF_HOOK_LOG:-/dev/null}"
{ printf 'hook=%s version=@VERSION@ stdin_bytes=' "$1"; cat | wc -c | tr -d ' '; } >> "$log" 2>/dev/null
echo '{}'
exit 0
