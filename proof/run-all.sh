#!/bin/sh
# Run every proof script, each in its own fresh scratch HOME, and keep the output.
# usage: run-all.sh [OUTPUT_DIR]     (default: a new temporary directory)
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
OUT=${1:-$(mktemp -d)}
mkdir -p "$OUT"
for s in a1-claude-local-marketplace a2-codex-project-scope a3-in-place-replace a4-codex-plugin-parts a5-sandboxed-commands timing; do
  echo "running $s ..."
  "$PROOF_DIR/$s.sh" > "$OUT/$s.txt" 2>&1
  grep -h -e '^CHECK' -e '^FINDING' -e '^ASSUMPTION' "$OUT/$s.txt"
done
echo "full output in $OUT"
