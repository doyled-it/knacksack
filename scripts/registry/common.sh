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
