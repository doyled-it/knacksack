#!/usr/bin/env bash
set -euo pipefail

scripts=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
version=1.2.3
targets=(aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl)
for index in "${!targets[@]}"; do
    printf '%064d  knacksack-%s-%s.tar.gz\n' "$((index + 1))" "$version" "${targets[$index]}"
done > "$scratch/SHA256SUMS"

"$scripts/render-formula.sh" "$version" "$scratch/SHA256SUMS" > "$scratch/knacksack.rb"
for index in "${!targets[@]}"; do
    url="https://github.com/doyled-it/knacksack/releases/download/v$version/knacksack-$version-${targets[$index]}.tar.gz"
    hash=$(printf '%064d' "$((index + 1))")
    awk -v url="url \"$url\"" -v hash="sha256 \"$hash\"" \
        'index($0, url) { getline; found = index($0, hash) } END { exit !found }' "$scratch/knacksack.rb"
done
grep -F 'bin.install "ks", "knacksack"' "$scratch/knacksack.rb"
grep -F 'system bin/"ks", "--version"' "$scratch/knacksack.rb"
ruby -c "$scratch/knacksack.rb"

sed '1d' "$scratch/SHA256SUMS" > "$scratch/missing"
cat "$scratch/SHA256SUMS" "$scratch/SHA256SUMS" > "$scratch/duplicates"
for invalid in missing duplicates; do
    if "$scripts/render-formula.sh" "$version" "$scratch/$invalid" > "$scratch/invalid.rb" 2>/dev/null; then
        printf 'Expected formula rendering to fail with %s checksums\n' "$invalid" >&2
        exit 1
    fi
    test ! -s "$scratch/invalid.rb"
done
printf 'Verified the four Homebrew URLs and their checksums\n'
