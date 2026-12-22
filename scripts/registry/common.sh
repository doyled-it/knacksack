#!/bin/sh
# shellcheck disable=SC2154
# Shared setup for the registry operator scripts.

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

registry_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
repo=$(CDPATH='' cd -- "$registry_dir/../.." && pwd -P)
worker_dir=$repo/crates/registry-worker

check_environment() {
    case "$environment" in staging|production) ;; *) usage ;; esac
}

tool_path() {
    path=$(command -v "$1") || return 0
    case "$path" in /*) ;; *) path=$(pwd -P)/$path ;; esac
    if [ -f "$path" ] && [ -x "$path" ]; then
        printf '%s\n' "$path"
    fi
}

show_tool() {
    printf '%s: %s\n' "$1" "${2:-unavailable}"
}

require_tool() {
    [ -n "$2" ] || fail "$1 was not found."
}

confirm_environment() {
    printf 'Type %s to continue: ' "$environment" >&2
    IFS= read -r confirmation && [ "$confirmation" = "$environment" ] ||
        fail "Confirmation failed: type $environment to continue."
}

wrangler() (
    cd "$worker_dir" || exit 1
    "$wrangler_bin" "$@"
)

registry_origin() {
    host=${KS_REGISTRY_HOST:-}
    case "$host" in
        ''|*[!A-Za-z0-9.-]*|.*|*.|*..*|-*|*-)
            fail 'Set KS_REGISTRY_HOST to the registry hostname without a scheme, port or path.'
            ;;
    esac
    printf 'https://%s\n' "$host"
}

registry_curl() {
    "$curl_bin" -q --proto '=https' --connect-timeout 10 --max-time 30 "$@"
}

registry_scratch() {
    scratch_base=$repo/docs/superpowers/registry-live
    mkdir -p "$scratch_base"
    run=$(mktemp -d "$scratch_base/$1.XXXXXXXX")
    trap 'rm -rf -- "$run"' EXIT
    trap 'exit 1' HUP INT TERM
}

registry_bucket() {
    # The tracked JSONC config uses standalone line comments only.
    # shellcheck disable=SC2016
    sed '/^[[:space:]]*\/\//d' "$worker_dir/wrangler.jsonc" |
        "$jq_bin" -er --arg env "$environment" '
            [.env[$env].r2_buckets[] | select(.binding == "INDEX") | .bucket_name]
            | select(length == 1) | .[0] | select(test("^[a-z0-9][a-z0-9-]*$"))
        '
}

# Keep deploy and switch status on the same response contract.
read_health() {
    # shellcheck disable=SC2016
    "$jq_bin" -sce --arg http "$1" '
        def failure:
            type == "object" and (.job == "daily" or .job == "hourly")
            and (.kind | type == "string") and (.at | fromdateiso8601 | type == "number");
        select(length == 1) | .[0] | select(
            (.frozen | type == "boolean") and (.paused | type == "boolean")
            and has("resign_age_hours")
            and (.resign_age_hours == null or (.resign_age_hours | type == "number" and . >= 0))
            and has("last_cron_failure") and (.last_cron_failure == null or (.last_cron_failure | failure))
            and (
                ($http == "200" and .status == "ok" and .frozen == false and .paused == false
                    and has("reason") and .reason == null and .last_cron_failure == null)
                or ($http == "503" and .status == "attention" and (.reason | type == "string" and length > 0))
            )
        )
    ' "$2"
}
