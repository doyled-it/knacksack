#!/bin/sh
set -eu

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"

usage() {
    fail 'Usage: deploy.sh <staging|production> [--yes [--first] [--skip-staging-gate]]'
}

environment=${1-}
check_environment
shift
yes=false
first=false
skip_staging=false
for option do
    case "$option" in
        --yes) [ "$yes" = false ] || usage; yes=true ;;
        --first) [ "$first" = false ] || usage; first=true ;;
        --skip-staging-gate)
            [ "$environment" = production ] && [ "$skip_staging" = false ] || usage
            skip_staging=true
            ;;
        *) usage ;;
    esac
done
if [ "$yes" = false ] && { [ "$first" = true ] || [ "$skip_staging" = true ]; }; then
    usage
fi

bind_registry_host

wrangler_bin=$(tool_path "${KS_WRANGLER:-wrangler}")
curl_bin=$(tool_path "${KS_CURL:-curl}")
jq_bin=$(tool_path "${KS_JQ:-jq}")
git_bin=$(tool_path git)
show_tool wrangler "$wrangler_bin"
show_tool curl "$curl_bin"
show_tool jq "$jq_bin"
show_tool git "$git_bin"
require_tool wrangler "$wrangler_bin"
require_tool git "$git_bin"

tree_status=$("$git_bin" -C "$repo" status --porcelain) || fail 'Could not inspect the Git tree.'
[ -z "$tree_status" ] || fail 'Git tree is dirty.'
echo 'Git tree is clean.'
branch=$("$git_bin" -C "$repo" branch --show-current)
[ "$environment" != production ] || [ "$branch" = main ] || fail 'Deploying to production requires main.'
printf 'Current branch: %s\n' "${branch:-detached HEAD}"
remotes=$("$git_bin" -C "$repo" branch -r --contains HEAD)
[ -n "$remotes" ] || fail 'HEAD is not on a remote-tracking branch.'
head=$("$git_bin" -C "$repo" rev-parse HEAD)
printf 'Pushed HEAD: %s\n' "$head"

registry_scratch deploy
printf 'Dry run for %s.\n' "$environment"
wrangler deploy --dry-run --env "$environment" --outdir "$run"
printf 'Bundle sizes in bytes:\n'
find "$run" -type f -exec wc -c {} \;
if [ "$yes" = false ]; then
    echo 'Dry run complete. Use --yes and type the environment name to deploy.'
    exit 0
fi

confirm_environment
if [ "$environment" = production ]; then
    if [ "$skip_staging" = true ]; then
        echo 'warning: skipping the staging gate.' >&2
    else
        [ "${KS_STAGING_PROVEN:-}" = "$head" ] ||
            fail 'Set KS_STAGING_PROVEN to HEAD after proving this commit in staging.'
        echo 'Staging proof matches HEAD.'
    fi
fi

require_tool curl "$curl_bin"
require_tool jq "$jq_bin"
origin=$(registry_origin)
if code=$(registry_curl -sS -o "$run/health.json" -w '%{http_code}' "$origin/v1/health"); then
    [ "$first" = false ] || fail 'Registry health responded. Remove --first.'
    case "$code" in 200|503) ;; *) fail "Registry health responded with HTTP $code." ;; esac
    health=$(read_health "$code" "$run/health.json") || fail 'Registry health data is invalid or incomplete.'
    if [ "$code" = 503 ]; then
        reason=$(printf '%s\n' "$health" | "$jq_bin" -r '.reason')
        printf 'Registry needs attention: %s.\n' "$reason" >&2
        if printf '%s\n' "$health" | "$jq_bin" -e '.frozen' >/dev/null; then
            fail 'Registry writer is frozen.'
        fi
        if printf '%s\n' "$health" | "$jq_bin" -e '
            .last_cron_failure != null and (now - (.last_cron_failure.at | fromdateiso8601) < 7200)
        ' >/dev/null; then
            fail 'Registry reported a cron failure less than 2 hours ago.'
        fi
    else
        echo 'Registry health check passed.'
    fi
elif [ "$code" != 000 ]; then
    fail "Registry health responded with HTTP $code."
elif [ "$first" = true ]; then
    echo 'warning: skipping the health check for a first deployment.' >&2
else
    fail 'Registry health is unreachable. Use --first only for the initial deployment.'
fi

[ "$("$git_bin" -C "$repo" rev-parse HEAD)" = "$head" ] &&
    [ "$("$git_bin" -C "$repo" branch --show-current)" = "$branch" ] ||
    fail 'The Git checkout changed during the dry run.'
tree_status=$("$git_bin" -C "$repo" status --porcelain) || fail 'Could not recheck the Git tree.'
[ -z "$tree_status" ] || fail 'Git tree is dirty.'
wrangler deploy --env "$environment"
