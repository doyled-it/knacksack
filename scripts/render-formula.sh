#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 || ! -f "$2" ]]; then
    printf 'error: expected a version and checksum file\n' >&2
    printf '  help: run scripts/render-formula.sh <version> <SHA256SUMS>\n' >&2
    exit 1
fi

version=$1
checksums=$2
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][a-zA-Z0-9.+-]+)?$ ]]; then
    printf 'error: expected a Cargo version without a leading v: %s\n' "$version" >&2
    exit 1
fi

checksum_for() {
    local archive="knacksack-$version-$1.tar.gz" digest
    if ! digest=$(LC_ALL=C awk -v archive="$archive" '
        substr($0, 67) == archive {
            if (substr($0, 65, 2) == "  " && length($1) == 64 && $1 ~ /^[0-9a-f]+$/) {
                digest = $1
            }
            entries++
        }
        END {
            if (entries != 1 || digest == "") exit 1
            print digest
        }
    ' "$checksums"); then
        printf 'error: expected one valid checksum for %s\n' "$archive" >&2
        printf '  help: run scripts/checksums.sh <out-dir> to rebuild SHA256SUMS\n' >&2
        return 1
    fi
    printf '%s\n' "$digest"
}

macos_arm=$(checksum_for aarch64-apple-darwin)
macos_intel=$(checksum_for x86_64-apple-darwin)
linux_arm=$(checksum_for aarch64-unknown-linux-musl)
linux_intel=$(checksum_for x86_64-unknown-linux-musl)
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
sed -e "s/@VERSION@/$version/g" \
    -e "s/@MACOS_ARM@/$macos_arm/g" -e "s/@MACOS_INTEL@/$macos_intel/g" \
    -e "s/@LINUX_ARM@/$linux_arm/g" -e "s/@LINUX_INTEL@/$linux_intel/g" \
    "$root/packaging/homebrew/knacksack.rb.tmpl"
