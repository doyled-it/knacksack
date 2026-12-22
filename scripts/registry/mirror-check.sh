#!/bin/sh
set -eu

fail() {
    printf '%s\n' "error: $*" >&2
    exit 1
}

[ "$#" -eq 3 ] || fail 'usage: mirror-check.sh <registry-url> <roots-file> <state-dir>'
url=${1%/}
roots=$2
state=$3
[ -n "$state" ] || fail 'state directory is required'
[ -f "$roots" ] || fail 'pinned roots file does not exist'
case "$url" in
    *[?\#@]*) fail 'use a registry HTTPS URL without credentials, query or fragment' ;;
    https://?*) ;;
    *) fail 'registry URL must begin with https://' ;;
esac
case "$state" in
    /*) ;;
    *) state=./$state ;;
esac

curl=${KS_CURL:-curl}
tools=${KS_REGISTRY_TOOLS:-registry-tools}
command -v jq >/dev/null 2>&1 || fail 'jq executable not found'
command -v "$curl" >/dev/null 2>&1 || fail 'curl executable not found'
command -v "$tools" >/dev/null 2>&1 || fail 'registry-tools executable not found'

# Before 8.4, curl only enforces the size cap when the server sends a length.
version=$("$curl" --version) || fail 'could not read the curl version'
version=${version#curl }
version=${version%% *}
major=${version%%.*}
minor=${version#*.}
minor=${minor%%.*}
[ "$major" -gt 8 ] || { [ "$major" -eq 8 ] && [ "$minor" -ge 4 ]; } ||
    fail 'curl 8.4 or newer is required'

for file in keys.json snapshot.json meta.json; do
    [ ! -L "$state/$file" ] || fail "$file may not be a symlink"
    if [ -e "$state/$file" ] && [ ! -f "$state/$file" ]; then
        fail "$file must be a regular file"
    fi
done

scratch=$(mktemp -d "${TMPDIR:-/tmp}/knacksack-mirror.XXXXXXXX") || exit 1
staged=
trap 'rm -rf -- "$scratch"; if [ -n "$staged" ]; then rm -rf -- "$staged"; fi' EXIT
trap 'exit 1' HUP INT TERM

fetch() {
    endpoint=$1
    limit=$2
    shift 2
    http_status=$("$curl" -q "$@" --silent --show-error --max-time 30 --proto '=https' --tlsv1.2 \
        --globoff --max-filesize "$limit" --write-out '%{http_code}' \
        --output "$scratch/$endpoint" -- "$url/v1/$endpoint") || return 1
    if [ "$http_status" != 200 ]; then
        printf 'error: unexpected HTTP %s from /v1/%s\n' "$http_status" "$endpoint" >&2
        return 1
    fi
}

health_failed=false
# A frozen writer returns 503 with a JSON body.
fetch health 65536 --fail-with-body || health_failed=true
if jq -e 'type == "object" and .frozen == true' "$scratch/health" >/dev/null 2>&1; then
    fail 'registry writer is frozen'
fi
if [ "$health_failed" = true ] ||
    ! jq -e 'type == "object" and .status == "ok" and .frozen == false' "$scratch/health" >/dev/null 2>&1; then
    fail 'could not fetch a healthy registry response from /v1/health'
fi

fetch_registry_files() {
    fetch meta.json 65536 --fail "$@" || fail 'could not fetch /v1/meta.json'
    fetch keys.json 65536 --fail "$@" || fail 'could not fetch /v1/keys.json'
    fetch snapshot.json 16777216 --fail "$@" || fail 'could not fetch /v1/snapshot.json'
}

verify_registry_files() {
    status=0
    "$tools" verify-meta "$@" 2> "$scratch/verify.err" || status=$?
}

set -- --meta "$scratch/meta.json" --keys "$scratch/keys.json" --root-keys "$roots" \
    --snapshot "$scratch/snapshot.json"
if [ -e "$state/meta.json" ]; then
    set -- "$@" --previous "$state/meta.json"
fi
if [ -e "$state/keys.json" ]; then
    set -- "$@" --previous-keys "$state/keys.json"
fi
fetch_registry_files
verify_registry_files "$@"
# A registry write can leave separately cached metadata and snapshot responses out of sync.
if [ "$status" -eq 1 ] &&
    grep -Fxq 'error: "snapshot.json": registry snapshot digest does not match metadata' "$scratch/verify.err"; then
    fetch_registry_files --header 'Cache-Control: no-cache'
    verify_registry_files "$@"
fi
cat "$scratch/verify.err" >&2
case "$status" in
    0|3) ;;
    1) exit 1 ;;
    *) fail 'registry-tools could not verify the mirror files' ;;
esac

mkdir -p -- "$state" || exit 1
staged=$(mktemp -d "$state/.mirror.XXXXXXXX") || exit 1
cp "$scratch/keys.json" "$scratch/snapshot.json" "$scratch/meta.json" "$staged" || exit 1
# Advance the local serial baseline after its matching key list and snapshot.
for file in keys.json snapshot.json meta.json; do
    mv -f -- "$staged/$file" "$state/$file" || exit 1
done
exit "$status"
