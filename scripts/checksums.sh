#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 || ! -d "$1" ]]; then
    printf 'error: expected a release archive directory\n  help: run scripts/checksums.sh <out-dir>\n' >&2
    exit 1
fi

cd -- "$1"
export LC_ALL=C
shopt -s nullglob
archives=(knacksack-*.tar.gz knacksack-*.zip)
if [[ ${#archives[@]} -eq 0 ]]; then
    printf 'error: found no release archives\n  help: run scripts/package.sh <target> <version> <bin-dir> <out-dir> first\n' >&2
    exit 1
fi

pending=$(mktemp .SHA256SUMS.XXXXXXXX)
trap 'rm -f -- "$pending"' EXIT
if command -v sha256sum > /dev/null; then
    sha256sum "${archives[@]}" > "$pending"
else
    shasum -a 256 "${archives[@]}" > "$pending"
fi
chmod 644 "$pending"
mv -f -- "$pending" SHA256SUMS
printf 'Wrote SHA256SUMS for %d archives\n' "${#archives[@]}"
