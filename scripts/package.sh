#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf 'error: %s\n' "$1" >&2
    printf '  help: run scripts/package.sh <target> <version> <bin-dir> <out-dir>\n' >&2
    exit 1
}

[[ $# -eq 4 ]] || usage 'expected four arguments'
target=$1
version=$2
bin_dir=$3
out_dir=$4

case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin|aarch64-unknown-linux-musl|x86_64-unknown-linux-musl)
        suffix=
        archive_extension=tar.gz
        ;;
    aarch64-pc-windows-msvc|x86_64-pc-windows-msvc)
        suffix=.exe
        archive_extension=zip
        ;;
    *) usage "unsupported release target: $target" ;;
esac
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][a-zA-Z0-9.+-]+)?$ ]] ||
    usage "expected a Cargo version without a leading v: $version"

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
mkdir -p -- "$out_dir"
out_dir=$(cd -- "$out_dir" && pwd)
scratch=$(mktemp -d "$out_dir/.package.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
directory="knacksack-$version-$target"
archive="$directory.$archive_extension"

mkdir -- "$scratch/$directory"
install -m 755 -- "$bin_dir/ks$suffix" "$bin_dir/knacksack$suffix" "$scratch/$directory/"
install -m 644 -- "$root/LICENSE" "$root/README.md" "$root/THIRD-PARTY-NOTICES.md" \
    "$scratch/$directory/"
(
    cd -- "$scratch"
    if [[ "$archive_extension" == zip ]]; then
        zip -q -r "$archive" "$directory"
    else
        COPYFILE_DISABLE=1 tar -czf "$archive" "$directory"
    fi
)
mv -f -- "$scratch/$archive" "$out_dir/$archive"
printf 'Packaged %s\n' "$out_dir/$archive"
