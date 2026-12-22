#!/bin/sh
set -eu
umask 077

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"

usage() {
    fail 'Usage: backup.sh <staging|production> <dir> [--date YYYY-MM-DD]'
}

environment=${1-}
check_environment
directory=${2-}
[ -n "$directory" ] || usage
shift 2
case "${1-}:$#" in
    :0) backup_date= ;;
    --date:2)
        backup_date=$2
        case "$backup_date" in
            [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]) ;;
            *) fail 'Backup date must be YYYY-MM-DD.' ;;
        esac
        ;;
    *) usage ;;
esac

bind_registry_host

wrangler_bin=$(tool_path "${KS_WRANGLER:-wrangler}")
curl_bin=$(tool_path "${KS_CURL:-curl}")
jq_bin=$(tool_path "${KS_JQ:-jq}")
git_bin=$(tool_path git)
sha_bin=$(tool_path shasum)
show_tool wrangler "$wrangler_bin"
show_tool curl "$curl_bin"
show_tool jq "$jq_bin"
show_tool git "$git_bin"
show_tool shasum "$sha_bin"
require_tool wrangler "$wrangler_bin"
require_tool curl "$curl_bin"
require_tool jq "$jq_bin"
require_tool git "$git_bin"
require_tool shasum "$sha_bin"
origin=$(registry_origin)
bucket=$(registry_bucket) || fail "Could not read the INDEX bucket for $environment."

outside_git() (
    unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_CEILING_DIRECTORIES GIT_DISCOVERY_ACROSS_FILESYSTEM
    if inside=$(LC_ALL=C "$git_bin" -C "$1" rev-parse --is-inside-work-tree 2>&1); then
        [ "$inside" = false ] || fail 'Backup destination is inside a Git work tree.'
    else
        case "$inside" in
            'fatal: not a git repository'*) ;;
            *) fail 'Could not determine whether the backup destination is inside Git.' ;;
        esac
    fi
)

case "$directory" in /*) ;; *) directory=$(pwd -P)/$directory ;; esac
parent=$directory
while [ ! -d "$parent" ]; do
    [ ! -e "$parent" ] && [ ! -L "$parent" ] || fail 'Backup destination must be a directory.'
    case "${parent##*/}" in
        .|..) fail 'Use an existing directory before a dot component in the backup path.' ;;
    esac
    parent=$(dirname -- "$parent")
done
outside_git "$parent"
mkdir -p -- "$directory"
directory=$(CDPATH='' cd -- "$directory" && pwd -P)
outside_git "$directory"

stamp=$(date -u +%Y%m%dT%H%M%SZ)
destination=$directory/$environment-$stamp
output=$destination.partial
[ ! -e "$destination" ] && [ ! -L "$destination" ] || fail "Backup destination exists: $destination"
if ! mkdir -- "$output"; then
    [ ! -e "$output" ] && [ ! -L "$output" ] || fail "Partial backup destination exists: $output"
    fail "Could not create backup destination: $output"
fi
trap 'rm -rf -- "$output"' EXIT
trap 'exit 1' HUP INT TERM

# Bound each public transfer, the number of listed files and their total.
max_file_bytes=16777216
max_files=10000
max_snapshot_bytes=536870912

download() {
    max_bytes=${2:-$max_file_bytes}
    [ "$max_bytes" -ne 0 ] || max_bytes=1
    mkdir -p -- "$output/$(dirname -- "$1")"
    status=$(registry_curl -fsS --max-filesize "$max_bytes" -H 'Cache-Control: no-cache' -o "$output/$1" -w '%{http_code}' "$origin/$1") &&
        [ "$status" = 200 ] || fail "Could not download $1."
}

sha256() {
    "$sha_bin" -a 256 < "$1" | cut -d ' ' -f 1
}

download v1/snapshot.json
download v1/meta.json
download v1/keys.json
digest=$("$jq_bin" -er '.snapshot_digest | select(type == "string")' "$output/v1/meta.json")
[ "$digest" = "sha256:$(sha256 "$output/v1/snapshot.json")" ] ||
    fail 'Snapshot SHA-256 mismatch against meta.json.'

# shellcheck disable=SC2016
"$jq_bin" -rs --argjson max_file "$max_file_bytes" --argjson max_files "$max_files" \
    --argjson max_total "$max_snapshot_bytes" '
    def valid:
        (.key | length <= 511 and test("\\Av1/(p|s)/[A-Za-z0-9._/-]+\\z")
            and (split("/") | all(. != "" and . != "." and . != "..")))
        and (.value.sha256 | type == "string" and test("\\A[0-9a-f]{64}\\z"))
        and (.value.len | type == "number" and . >= 0 and . <= $max_file and floor == .);
    if length != 1 then error("expected one snapshot") else .[0] end
    | if .v != 1 or (.files | type) != "object" then error("expected a v1 snapshot")
      elif (.files | length) > $max_files then error("too many entries")
      else (.files | to_entries) as $entries
          | if all($entries[]; valid) and (([$entries[].value.len] | add // 0) <= $max_total)
            then $entries[] | [.key, .value.sha256, .value.len] | @tsv
            else error("invalid path, digest or size")
            end
      end
' "$output/v1/snapshot.json" > "$output/.entries" || fail 'Registry returned invalid snapshot entries.'

while read -r path hash length; do
    download "$path" "$length"
    [ "$(sha256 "$output/$path")" = "$hash" ] || fail "SHA-256 mismatch for $path."
    size=$(wc -c < "$output/$path" | tr -d ' ')
    [ "$size" -eq "$length" ] || fail "Length mismatch for $path."
done < "$output/.entries"
rm -- "$output/.entries"

mkdir "$output/_state"
get_state() {
    wrangler r2 object get "$bucket/_state/$1.json" --remote --env "$environment" \
        --file "$output/_state/.download" &&
        "$jq_bin" -e 'type == "object"' "$output/_state/.download" >/dev/null &&
        mv -- "$output/_state/.download" "$output/_state/$1.json"
}

if [ -n "$backup_date" ]; then
    get_state "$backup_date" || fail "Could not fetch the state export for $backup_date."
elif ! get_state "$(date -u +%Y-%m-%d)"; then
    yesterday=$(date -u -d yesterday +%Y-%m-%d 2>/dev/null || date -u -v-1d +%Y-%m-%d)
    get_state "$yesterday" || fail 'Could not fetch the state export for today or yesterday.'
fi

[ ! -e "$destination" ] && [ ! -L "$destination" ] || fail "Backup destination exists: $destination"
mv -- "$output" "$destination"
trap - EXIT HUP INT TERM
printf 'Backup written to %s\n' "$destination"
