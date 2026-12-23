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

bind_registry_host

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
        code=$(registry_curl -sS -D "$run/health.headers" -o "$run/health.json" -w '%{http_code}' "$origin/v1/health") ||
            fail 'Kill switch could not read registry health.'
        report_health_age "$run/health.headers"
        case "$code" in 200|503) ;; *) fail "Registry health responded with HTTP $code." ;; esac
        health=$(read_health "$code" "$run/health.json") || fail 'Registry health data is invalid or incomplete.'
        paused=$(printf '%s\n' "$health" | "$jq_bin" -r '.paused')
        case "$paused" in
            true) echo 'Publishes are paused.' ;;
            false) echo 'Publishes are enabled.' ;;
            *) fail 'Registry health did not report the kill switch state.' ;;
        esac
        ;;
esac
