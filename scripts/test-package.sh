#!/usr/bin/env bash
set -euo pipefail

scripts=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
bin="$scratch/bin"
out="$scratch/out"
mkdir -p "$bin" "$out"
for name in ks knacksack ks.exe knacksack.exe; do
    printf 'Test executable %s\n' "$name" > "$bin/$name"
done

version=1.2.3
targets=(
    aarch64-apple-darwin x86_64-apple-darwin
    aarch64-unknown-linux-musl x86_64-unknown-linux-musl
    aarch64-pc-windows-msvc x86_64-pc-windows-msvc
)
for target in "${targets[@]}"; do
    "$scripts/package.sh" "$target" "$version" "$bin" "$out"
    directory="knacksack-$version-$target"
    mkdir "$scratch/$target"
    case "$target" in
        *-windows-msvc)
            extension=.exe
            listing=$(unzip -Z1 "$out/$directory.zip")
            unzip -q "$out/$directory.zip" -d "$scratch/$target"
            ;;
        *)
            extension=
            listing=$(tar -tzf "$out/$directory.tar.gz")
            tar -xzf "$out/$directory.tar.gz" -C "$scratch/$target"
            ;;
    esac

    expected=$(printf '%s\n' "$directory/" "$directory/LICENSE" "$directory/README.md" \
        "$directory/THIRD-PARTY-NOTICES.md" \
        "$directory/knacksack$extension" "$directory/ks$extension" | LC_ALL=C sort)
    test "$(printf '%s\n' "$listing" | LC_ALL=C sort)" = "$expected"
    for name in "knacksack$extension" "ks$extension"; do
        extracted="$scratch/$target/$directory/$name"
        test ! -L "$extracted"
        cmp "$bin/$name" "$extracted"
        if [[ -z "$extension" ]]; then
            test -x "$extracted"
        fi
    done
    cmp "$scripts/../LICENSE" "$scratch/$target/$directory/LICENSE"
    cmp "$scripts/../README.md" "$scratch/$target/$directory/README.md"
    cmp "$scripts/../THIRD-PARTY-NOTICES.md" "$scratch/$target/$directory/THIRD-PARTY-NOTICES.md"
done

touch "$out/install.sh"
"$scripts/checksums.sh" "$out"
test "$(wc -l < "$out/SHA256SUMS" | tr -d '[:space:]')" = 6
LC_ALL=C awk 'length($1) != 64 || $1 !~ /^[0-9a-f]+$/ || substr($0,65,2) != "  " ||
    substr($0,67) !~ /^knacksack-1\.2\.3-[[:alnum:]_-]+\.(tar\.gz|zip)$/ { exit 1 }' "$out/SHA256SUMS"
(
    cd "$out"
    if command -v sha256sum > /dev/null; then
        sha256sum --check SHA256SUMS
    else
        shasum -a 256 -c SHA256SUMS
    fi
)
printf 'Verified the six archive layouts and SHA256SUMS\n'
