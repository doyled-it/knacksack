#!/bin/sh
set -eu

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"

usage() {
    fail 'Usage: kill-switch.sh <on|off|status> <staging|production>'
}

[ "$#" -eq 2 ] || usage
action=$1
environment=$2
check_environment
case "$action" in on|off|status) ;; *) usage ;; esac

wrangler_bin=$(tool_path "${KS_WRANGLER:-wrangler}")
curl_bin=$(tool_path "${KS_CURL:-curl}")
jq_bin=$(tool_path "${KS_JQ:-jq}")
show_tool wrangler "$wrangler_bin"
show_tool curl "$curl_bin"
show_tool jq "$jq_bin"

case "$action" in
    on|off)
        require_tool wrangler "$wrangler_bin"
        printf 'Set kill switch %s for %s.\n' "$action" "$environment"
        confirm_environment
        if [ "$action" = on ]; then
            printf '1\n' | wrangler secret put KILL_SWITCH --env "$environment"
        else
            wrangler secret delete KILL_SWITCH --env "$environment"
        fi
        ;;
    status)
        require_tool curl "$curl_bin"
        require_tool jq "$jq_bin"
        origin=$(registry_origin)
        registry_scratch kill-switch
        code=$(registry_curl -sS -o "$run/health.json" -w '%{http_code}' "$origin/v1/health") ||
            fail 'Kill switch could not read registry health.'
        case "$code" in 200|503) ;; *) fail "Registry health responded with HTTP $code." ;; esac
        # shellcheck disable=SC2016
        paused=$("$jq_bin" -r --arg code "$code" '
            if ($code == "503" and .frozen != true) or (.kill_switch | type) != "boolean"
            then error("missing kill switch status")
            else .kill_switch
            end
        ' "$run/health.json") || fail 'Registry health did not report the kill switch state.'
        case "$paused" in
            true) echo 'Publishes are paused.' ;;
            false) echo 'Publishes are enabled.' ;;
            *) fail 'Registry health did not report the kill switch state.' ;;
        esac
        ;;
esac
