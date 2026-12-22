#!/bin/sh
set +x
set -eu

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"

usage() {
    fail 'Usage: bootstrap.sh <staging|production> [--yes]'
}

environment=${1-}
check_environment
shift
case "${1-}:$#" in
    :0) yes=false ;;
    --yes:1) yes=true ;;
    *) usage ;;
esac

bind_registry_host

wrangler_bin=$(tool_path "${KS_WRANGLER:-wrangler}")
jq_bin=$(tool_path "${KS_JQ:-jq}")
show_tool wrangler "$wrangler_bin"
show_tool jq "$jq_bin"
require_tool jq "$jq_bin"
if [ "$yes" = true ]; then
    config_digest=$(registry_config_digest) || fail 'Could not hash the Worker configuration.'
fi
bucket=$(registry_bucket) || fail "Could not read the INDEX bucket for $environment."

printf '%s\n' \
    "wrangler r2 bucket create $bucket --env $environment" \
    "wrangler secret put GITHUB_API_TOKEN --env $environment" \
    "wrangler secret put OAUTH_CLIENT_SECRET --env $environment"
if [ "$yes" = true ]; then
    require_tool wrangler "$wrangler_bin"
    [ -t 0 ] || fail 'Bootstrap requires a terminal for Wrangler secret prompts.'
    confirm_environment
    require_unchanged_registry_config "$config_digest"
    if output=$(wrangler r2 bucket create "$bucket" --env "$environment" </dev/null 2>&1); then
        printf '%s\n' "$output"
    elif printf '%s\n' "$output" | grep -Eq 'code: 10004([^0-9]|$)'; then
        printf 'Bucket %s already exists.\n' "$bucket"
    else
        printf '%s\n' "$output" >&2
        fail "Could not create bucket $bucket."
    fi
    require_unchanged_registry_config "$config_digest"
    wrangler secret put GITHUB_API_TOKEN --env "$environment"
    require_unchanged_registry_config "$config_digest"
    wrangler secret put OAUTH_CLIENT_SECRET --env "$environment"
else
    echo 'Plan only. Run with --yes in a terminal to enter the secrets at Wrangler prompts.'
fi
printf '%s\n' \
    "Set ONLINE_KEY_SEED using ceremony.sh for $environment." \
    "Upload keys.json with publish-keys.sh for $environment." \
    'Attach the custom domain to the Worker after the first deployment.'
