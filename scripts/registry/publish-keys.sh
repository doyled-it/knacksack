#!/bin/sh
set -eu

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"

usage() {
    fail 'Usage: publish-keys.sh <staging|production> <keys.json> [--yes] [--live-list-unreachable]'
}

environment=${1-}
check_environment
input=${2-}
[ -n "$input" ] || usage
shift 2
yes=false
live_list_unreachable=false
for option do
    case "$option" in
        --yes) [ "$yes" = false ] || usage; yes=true ;;
        --live-list-unreachable)
            [ "$live_list_unreachable" = false ] || usage
            live_list_unreachable=true
            ;;
        *) usage ;;
    esac
done

bind_registry_host

tools_bin=$(tool_path "${KS_REGISTRY_TOOLS:-registry-tools}")
wrangler_bin=$(tool_path "${KS_WRANGLER:-wrangler}")
curl_bin=$(tool_path "${KS_CURL:-curl}")
jq_bin=$(tool_path "${KS_JQ:-jq}")
show_tool registry-tools "$tools_bin"
show_tool wrangler "$wrangler_bin"
show_tool curl "$curl_bin"
show_tool jq "$jq_bin"
[ -n "${KS_REGISTRY_ROOT_KEYS:-}" ] || fail 'Set KS_REGISTRY_ROOT_KEYS to the pinned public roots.'
require_tool registry-tools "$tools_bin"
require_tool curl "$curl_bin"
require_tool jq "$jq_bin"

[ -f "$input" ] || fail 'Specify a readable keys.json file.'
registry_scratch publish-keys
candidate=$run/keys.json
cp -- "$input" "$candidate"
if [ "$yes" = true ]; then
    candidate_digest=$(registry_file_digest "$candidate") || fail 'Could not hash keys.json.'
    config_digest=$(registry_config_digest) || fail 'Could not hash the Worker configuration.'
fi

set -f
set -- verify-keys
# KS_REGISTRY_ROOT_KEYS is a whitespace-delimited list of public ID:BASE64 pairs.
# shellcheck disable=SC2086
for root in $KS_REGISTRY_ROOT_KEYS; do
    set -- "$@" --root "$root"
done
[ "$#" -gt 1 ] || fail 'Set KS_REGISTRY_ROOT_KEYS to the pinned public roots.'
# shellcheck disable=SC2016
registry_config | "$jq_bin" -er --arg env "$environment" '
    .env[$env].vars.SERVICE_CONFIG_OVERLAY | select(type == "string")
' > "$run/overlay.toml" || fail "Could not read the Worker configuration for $environment."
if "$tools_bin" "$@" --root-overlay "$run/overlay.toml" --file "$candidate"; then
    :
else
    [ "$?" -eq 3 ] || fail 'keys.json did not verify with the pinned roots.'
fi

printf 'Verified keys against the %s Worker root pins.\n' "$environment"

serial() {
    "$jq_bin" -er '.serial | select(type == "number" and . >= 1 and . <= 9007199254740991 and floor == .)' "$1"
}
candidate_serial=$(serial "$candidate") || fail 'Could not read the verified keys serial.'
origin=$(registry_origin)
bucket=$(registry_bucket) || fail "Could not read the INDEX bucket for $environment."
printf 'Publish keys serial %s to %s/v1/keys.json for %s.\n' "$candidate_serial" "$bucket" "$environment"
read_live_binding() {
    if code=$(registry_curl -fsS -H 'Cache-Control: no-cache' -o "$run/live.json" -w '%{http_code}' "$origin/v1/keys.json"); then
        [ "$code" = 200 ] || fail "Live keys.json responded with HTTP $code."
        serial "$run/live.json" || fail 'Could not read the live keys serial.'
    else
        case "$code" in
            404) echo 'absent' ;;
            000) echo 'unreachable' ;;
            *) fail "Live keys.json responded with HTTP $code." ;;
        esac
    fi
}

live_binding=$(read_live_binding) || exit 1
case "$live_binding" in
    absent) echo 'Live keys.json is absent.' ;;
    unreachable)
        if [ "$yes" = true ] && [ "$live_list_unreachable" = false ]; then
            fail 'Uploading without reachability requires --live-list-unreachable. Confirm the serial from deployment records.'
        fi
        echo 'warning: live keys.json is unreachable. Confirm the serial from deployment records.' >&2
        ;;
    *)
        [ "$candidate_serial" -gt "$live_binding" ] ||
            fail "Candidate serial $candidate_serial must be higher than live serial $live_binding."
        printf 'Candidate serial exceeds live serial %s.\n' "$live_binding"
        ;;
esac

if [ "$yes" = false ]; then
    echo 'Plan only. Use --yes and type the environment name to upload.'
    exit 0
fi
require_tool wrangler "$wrangler_bin"
confirm_environment
[ "$(read_live_binding)" = "$live_binding" ] ||
    fail 'Live keys list changed while waiting for confirmation.'
require_unchanged_registry_config "$config_digest"
[ "$(registry_file_digest "$input")" = "$candidate_digest" ] &&
    [ "$(registry_file_digest "$candidate")" = "$candidate_digest" ] ||
    fail 'keys.json changed while waiting for confirmation.'
wrangler r2 object put "$bucket/v1/keys.json" --file "$candidate" \
    --content-type application/json --remote --env "$environment"
