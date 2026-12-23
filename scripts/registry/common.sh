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

bind_registry_host() {
    # shellcheck source=scripts/registry/environments.env
    . "$registry_dir/environments.env"
    case "$environment" in
        staging) registry_host=$STAGING_HOST ;;
        production) registry_host=$PRODUCTION_HOST ;;
    esac
    if [ "${KS_REGISTRY_HOST-$registry_host}" != "$registry_host" ]; then
        fail "KS_REGISTRY_HOST does not match $environment (expected $registry_host)."
    fi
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
    expected_phrase=${1:-$environment}
    printf 'Type %s to continue: ' "$expected_phrase" >&2
    IFS= read -r confirmation && [ "$confirmation" = "$expected_phrase" ] ||
        fail "Confirmation failed: type $expected_phrase to continue."
}

wrangler() (
    cd "$worker_dir" || exit 1
    "$wrangler_bin" "$@"
)

registry_origin() {
    printf 'https://%s\n' "$registry_host"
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

registry_config() {
    # The tracked JSONC config uses standalone line comments only.
    sed '/^[[:space:]]*\/\//d' "$worker_dir/wrangler.jsonc"
}

registry_file_digest() {
    digest=$(shasum -a 256 < "$1") || return 1
    printf '%s\n' "${digest%% *}"
}

registry_config_digest() {
    registry_file_digest "$worker_dir/wrangler.jsonc"
}

require_unchanged_registry_config() {
    [ "$(registry_config_digest)" = "$1" ] ||
        fail 'Worker configuration changed after the preflight.'
}

registry_bucket() {
    # shellcheck disable=SC2016
    registry_config | "$jq_bin" -er --arg env "$environment" '
            [.env[$env].r2_buckets[] | select(.binding == "INDEX") | .bucket_name]
            | select(length == 1) | .[0] | select(test("^[a-z0-9][a-z0-9-]*$"))
        '
}

# Keep deploy and switch status on the same response contract.
read_health() {
    # shellcheck disable=SC2016
    "$jq_bin" -sce --arg http "$1" --arg env "$environment" '
        def failure:
            type == "object" and (.job == "daily" or .job == "hourly")
            and (.kind | type == "string") and (.at | fromdateiso8601 | type == "number");
        select(length == 1) | .[0]
        | if .deployment_id != $env then error("health deployment_id does not match " + $env) else . end
        | select(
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

report_health_age() {
    age=$(awk 'tolower($1) == "age:" { sub(/\r$/, "", $2); if ($2 ~ /^[0-9]+$/) age = $2 }
        END { if (age != "") print age }' "$1")
    if [ -n "$age" ]; then
        printf 'Registry health is cached (Age: %s seconds, up to 30 seconds of lag).\n' "$age"
    fi
}
