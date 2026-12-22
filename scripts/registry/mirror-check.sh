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
scratch=$(mktemp -d "${TMPDIR:-/tmp}/knacksack-mirror.XXXXXXXX") || exit 1
staged=
trap 'rm -rf -- "$scratch"; if [ -n "$staged" ]; then rm -rf -- "$staged"; fi' EXIT
trap 'exit 1' HUP INT TERM

fetch() {
    endpoint=$1
    limit=$2
    shift 2
    "$curl" -q "$@" --silent --show-error --max-time 30 --proto '=https' --tlsv1.2 \
        --globoff --max-filesize "$limit" --output "$scratch/$endpoint" -- "$url/v1/$endpoint"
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
fetch meta.json 65536 --fail || fail 'could not fetch /v1/meta.json'
fetch keys.json 65536 --fail || fail 'could not fetch /v1/keys.json'
fetch snapshot.json 16777216 --fail || fail 'could not fetch /v1/snapshot.json'

set -- --meta "$scratch/meta.json" --keys "$scratch/keys.json" --root-keys "$roots" \
    --snapshot "$scratch/snapshot.json"
if [ -e "$state/meta.json" ]; then
    set -- "$@" --previous "$state/meta.json"
fi
status=0
"$tools" verify-meta "$@" || status=$?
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
