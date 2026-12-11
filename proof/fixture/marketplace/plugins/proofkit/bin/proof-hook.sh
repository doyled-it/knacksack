#!/bin/sh
# Records that the hook ran, then prints a JSON object so the agent has valid output.
log="${PROOF_HOOK_LOG:-/dev/null}"
{ printf 'hook=%s version=@VERSION@ stdin_bytes=' "$1"; cat | wc -c | tr -d ' '; } >> "$log" 2>/dev/null
if [ -n "${PROOF_TRY_WRITE:-}" ]; then
  if echo x > "$PROOF_TRY_WRITE" 2>/dev/null; then echo "forbidden_write=allowed" >> "$log"; else echo "forbidden_write=denied" >> "$log"; fi
fi
echo '{}'
exit 0
