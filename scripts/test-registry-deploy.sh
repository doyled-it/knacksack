#!/bin/sh
set -eu

case "$#" in
    0) ;;
    2)
        case "$1:$2" in /*:/*) ;; *) echo 'Use absolute fixture paths.' >&2; exit 2 ;; esac
        test -x "$1" && test -d "$2" || exit 2
        ;;
    *) echo 'Usage: test-registry-deploy.sh [<registry-tools> <private fixture directory outside Git>]' >&2
       exit 2 ;;
esac

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
repo=$(dirname "$scripts")
scratch_base=$repo/docs/superpowers/registry-live
mkdir -p "$scratch_base"
scratch=$(mktemp -d "$scratch_base/test-deploy.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
REAL_GIT=$(command -v git)
REAL_DATE=$(command -v date)
# Keep the tracked Worker configuration and ceremony inputs untouched.
mkdir -p "$scratch/checkout/scripts" "$scratch/checkout/crates/registry-worker"
# Pin the shipped operator targets before replacing them with local fixture hosts.
(
    public_zone=knacksack.doyled-it.com
    # shellcheck source=scripts/registry/environments.env
    . "$scripts/registry/environments.env"
    test "$STAGING_HOST" = "registry-staging.$public_zone"
    test "$PRODUCTION_HOST" = "registry.$public_zone"
)
cp -R "$scripts/registry" "$scratch/checkout/scripts/"
cp "$repo/crates/registry-worker/wrangler.jsonc" "$scratch/checkout/crates/registry-worker/"
scripts=$scratch/checkout/scripts
config=$scratch/checkout/crates/registry-worker/wrangler.jsonc
STAGING_HOST=staging.example.org
PRODUCTION_HOST=production.example.org
printf 'STAGING_HOST=%s\nPRODUCTION_HOST=%s\n' "$STAGING_HOST" "$PRODUCTION_HOST" > "$scripts/registry/environments.env"
export STAGING_HOST PRODUCTION_HOST

set_overlay() {
    jq --arg env "$1" --arg fragment "$2" '
        .env[$env].vars.SERVICE_CONFIG_OVERLAY += $fragment
    ' "$config" > "$config.next"
    mv "$config.next" "$config"
}

sed '/^[[:space:]]*\/\//d' "$config" > "$config.next"
mv "$config.next" "$config"
set_overlay staging '
[root_keys]
primary = "fixture-root"
secondary = "fixture-root"'
set_overlay production '
[root_keys]
primary = "production-root"
secondary = "production-root"'
mkdir "$scratch/bin" "$scratch/home"
KS_WRANGLER=$scratch/bin/wrangler
KS_CURL=$scratch/bin/curl
KS_REGISTRY_TOOLS=$scratch/bin/registry-tools
WRANGLER_LOG=$scratch/wrangler.log
CURL_LOG=$scratch/curl.log
TOOLS_LOG=$scratch/tools.log
export REAL_GIT REAL_DATE KS_WRANGLER KS_CURL KS_REGISTRY_TOOLS WRANGLER_LOG CURL_LOG TOOLS_LOG
HOME=$scratch/home
PATH=$scratch/bin:$PATH
export HOME PATH
unset KS_STAGING_PROVEN KS_REGISTRY_ROOT_KEYS KS_REGISTRY_HOST KS_JQ

cat > "$scratch/bin/git" <<'STUB'
#!/bin/sh
set -eu
if [ "${1-}" = -C ]; then
    cd "$2"
    shift 2
fi
case "$*" in
    'status --porcelain --untracked-files=normal')
        if [ -f "${UNTRACKED_MARKER:-/dev/null}" ]; then
            echo '?? after-confirmation'
        else
            printf '%s' "${DIRTY_TREE:-}"
        fi
        ;;
    'status --porcelain') : ;;
    'branch --show-current') printf '%s' "${TEST_BRANCH:-test-branch}" ;;
    'branch -r --contains HEAD') [ "${UNPUSHED:-0}" = 1 ] || echo origin/test-branch ;;
    'rev-parse HEAD')
        if [ -f "${PROMPT_CHECKOUT:-${CHANGE_CHECKOUT:-/dev/null}}" ]; then
            echo bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
        else
            echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
        fi
        ;;
    'ls-remote origin refs/heads/main')
        [ "${REMOTE_ERROR:-0}" = 0 ] || exit 2
        printf '%s\trefs/heads/main\n' "${REMOTE_MAIN:-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa}"
        ;;
    'rev-parse --is-inside-work-tree')
        if [ "$(pwd -P)" = "${BACKUP_TEST_DEST:-}" ]; then
            # The suite must keep even successful backup fixtures inside scratch.
            echo false
        else
            exec "$REAL_GIT" "$@"
        fi
        ;;
    *) exec "$REAL_GIT" "$@" ;;
esac
STUB
cat > "$KS_WRANGLER" <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$WRANGLER_LOG"
case "$*" in
    'deploy --dry-run '*)
        while [ "$1" != --outdir ]; do shift; done
        echo 'test bundle' > "$2/index.js"
        ;;
    'deploy --env '*) ;;
    'r2 object put '*) ;;
    'r2 object get '*)
        key=$4
        if [ "${DO_BACKUP:-}" = previous ] && [ "${key##*/}" = "$(date -u +%Y-%m-%d).json" ]; then
            exit 1
        fi
        while [ "$1" != --file ]; do shift; done
        case "$2" in *.partial/_state/.download) ;; *) exit 99 ;; esac
        printf '%s\n' '{"holds":[],"pins":[]}' > "$2"
        ;;
    'secret put KILL_SWITCH '*) test "$(cat)" = 1 ;;
    'secret delete KILL_SWITCH '*) ;;
    'r2 bucket create '*)
        case "${BUCKET_RESULT:-created}" in
            exists) echo 'The bucket already exists. [code: 10004]' >&2; exit 1 ;;
            denied) echo 'Permission denied. [code: 10003]' >&2; exit 1 ;;
        esac
        ;;
    'secret put GITHUB_API_TOKEN '*|'secret put OAUTH_CLIENT_SECRET '*)
        IFS= read -r value
        case "$2:$3:$value" in
            put:GITHUB_API_TOKEN:fixture-token|put:OAUTH_CLIENT_SECRET:fixture-secret) ;;
            *) exit 99 ;;
        esac
        ;;
    *) exit 99 ;;
esac
STUB
cat > "$KS_CURL" <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$CURL_LOG"
[ "$1" = -q ] && [ "$2" = --proto ] && [ "$3" = '=https' ] || exit 98
out=
headers=
format=
while [ "$#" -gt 1 ]; do
    case "$1" in
        -f*) fail_http=true ;;
        -o) out=$2; shift ;;
        -D) headers=$2; shift ;;
        -w) format=$2; shift ;;
    esac
    shift
done
case "$1" in
    "https://$STAGING_HOST/"*) deployment=staging ;;
    "https://$PRODUCTION_HOST/"*) deployment=production ;;
    *) exit 99 ;;
esac
case "${1#https://*/}" in
    v1/health)
        if [ -n "${CHANGE_CHECKOUT:-}" ]; then : > "$CHANGE_CHECKOUT"; fi
        if [ -n "${DIRTY_AFTER_HEALTH:-}" ]; then : > "$DIRTY_AFTER_HEALTH"; fi
        code=200
        case "${HEALTH:-healthy}" in
            unreachable) [ -z "$format" ] || printf '000'; exit 7 ;;
            http-error) code=503; body='{"status":"error"}' ;;
            frozen) code=503
                body='{"frozen":true,"paused":false,"status":"attention","reason":"writer frozen","last_cron_failure":null,"resign_age_hours":0}'
                ;;
            recent) code=503
                now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
                body='{"frozen":false,"paused":false,"status":"attention","reason":"hourly job failed","last_cron_failure":{"job":"hourly","kind":"index_busy","at":"'"$now"'"},"resign_age_hours":0}'
                ;;
            old) code=503
                body='{"frozen":false,"paused":false,"status":"attention","reason":"hourly job failed","last_cron_failure":{"job":"hourly","kind":"index_busy","at":"2000-01-01T00:00:00Z"},"resign_age_hours":0}'
                ;;
            paused) code=503
                body='{"frozen":false,"paused":true,"status":"attention","reason":"kill switch on (invalid value)","last_cron_failure":null,"resign_age_hours":0}'
                ;;
            healthy)
                body='{"frozen":false,"paused":false,"status":"ok","reason":null,"last_cron_failure":null,"resign_age_hours":null}'
                ;;
            legacy) body='{"frozen":false,"kill_switch":false}' ;;
            *) exit 99 ;;
        esac
        body=$(printf '%s\n' "$body" | jq -c --arg id "${HEALTH_DEPLOYMENT:-$deployment}" '.deployment_id = $id')
        ;;
    v1/keys.json)
        case "${LIVE_KEYS:-initial}" in
            initial) [ -z "$format" ] || printf '404'; exit 22 ;;
            unreachable) [ -z "$format" ] || printf '000'; exit 7 ;;
            broken) [ -z "$format" ] || printf '503'; exit 22 ;;
            file) body=$(cat "$PUBLIC_FILES/v1/keys.json") ;;
            changing) body=$(cat "$LIVE_KEYS_FILE") ;;
            *) body=$LIVE_KEYS ;;
        esac
        ;;
    v1/*)
        key=${1#https://*/}
        if [ "${CORRUPT_FILE:-}" = "$key" ]; then
            body=corrupted
        else
            body=$(cat "$PUBLIC_FILES/$key")
        fi
        ;;
    *) exit 99 ;;
esac
if [ -n "$headers" ]; then printf 'HTTP/1.1 %s\r\nAge: 12\r\n\r\n' "${code:-200}" > "$headers"; fi
if [ -n "$out" ]; then printf '%s\n' "$body" > "$out"; else printf '%s\n' "$body"; fi
[ -z "$format" ] || printf '%s' "${code:-200}"
[ "${code:-200}" -lt 400 ] || [ "${fail_http:-false}" = false ] || exit 22
STUB
cat > "$KS_REGISTRY_TOOLS" <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$TOOLS_LOG"
[ "$#" -eq 9 ] && [ "$1" = verify-keys ] &&
    [ "$2" = --root ] && [ "$4" = --root ] &&
    [ "$6" = --root-overlay ] && [ -f "$7" ] &&
    [ "$8" = --file ] && [ -f "$9" ] || exit 99
for pin in "$3" "$5"; do
    grep -Fxq "${pin%%:*} = \"${pin#*:}\"" "$7" || {
        printf '%s is not in root_keys\n' "${pin%%:*}" >&2
        exit 1
    }
done
case "${VERIFY_KEYS_EXIT:-0}" in
    0) echo '40 days left until keys.json expires' ;;
    1) echo 'registry keys expired' >&2; exit 1 ;;
    3) echo '4 days left until keys.json expires'; exit 3 ;;
    *) exit 99 ;;
esac
STUB
cat > "$scratch/bin/date" <<'STUB'
#!/bin/sh
set -eu
case "$*" in
    '-u +%Y%m%dT%H%M%SZ') echo 20261221T121500Z ;;
    *) exec "$REAL_DATE" "$@" ;;
esac
STUB
chmod +x "$scratch/bin/git" "$scratch/bin/date" "$KS_WRANGLER" "$KS_CURL" "$KS_REGISTRY_TOOLS"

cd "$scratch"
clear_logs() {
    : > "$WRANGLER_LOG"
    : > "$CURL_LOG"
    : > "$TOOLS_LOG"
}

reject() {
    expected=$1
    shift
    if "$@" > result 2>&1; then
        echo "Expected refusal: $expected" >&2
        cat result >&2
        exit 1
    fi
    if ! grep -F "$expected" result; then
        cat result >&2
        exit 1
    fi
}

no_deploy() {
    if grep -q '^deploy --env' "$WRANGLER_LOG"; then
        cat "$WRANGLER_LOG" >&2
        exit 1
    fi
}

environment_cases() {
    printf '{"serial":2}\n' > "$scratch/key-list.json"
    for target in staging production; do
        case "$target" in
            staging) other=production; other_host=$PRODUCTION_HOST; other_pins='primary:production-root secondary:production-root' ;;
            production) other=staging; other_host=$STAGING_HOST; other_pins='primary:fixture-root secondary:fixture-root' ;;
        esac
        clear_logs
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/deploy.sh" "$target"
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/bootstrap.sh" "$target"
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/kill-switch.sh" status "$target"
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/kill-switch.sh" on "$target"
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/backup.sh" "$target" "$scratch/backup"
        KS_REGISTRY_HOST=$other_host reject 'KS_REGISTRY_HOST does not match' sh "$scripts/registry/publish-keys.sh" "$target" "$scratch/key-list.json"
        test ! -s "$CURL_LOG"
        test ! -s "$WRANGLER_LOG"
        test ! -s "$TOOLS_LOG"

        KS_REGISTRY_ROOT_KEYS=$other_pins reject 'not in root_keys' \
            sh "$scripts/registry/publish-keys.sh" "$target" "$scratch/key-list.json" --yes
        test ! -s "$CURL_LOG"
        test ! -s "$WRANGLER_LOG"
        HEALTH_DEPLOYMENT=$other reject 'deployment_id does not match' sh "$scripts/registry/kill-switch.sh" status "$target"
        printf '%s\n' "$target" | TEST_BRANCH=main HEALTH_DEPLOYMENT=$other \
            KS_STAGING_PROVEN=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
            reject 'deployment_id does not match' sh "$scripts/registry/deploy.sh" "$target" --yes
        no_deploy
    done
}


change_at_prompt() {
    python3 -c '
import os
import pty
import select
import subprocess
import sys
import time
from pathlib import Path

path, contents, reply = sys.argv[1:4]
master, slave = pty.openpty()
with subprocess.Popen(sys.argv[4:], stdin=slave, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as child:
    os.close(slave)
    received = b""
    deadline = time.monotonic() + 20
    try:
        while b" to continue: " not in received:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([child.stdout], [], [], remaining)[0]:
                sys.exit("Confirmation prompt did not appear")
            chunk = os.read(child.stdout.fileno(), 4096)
            if not chunk:
                sys.exit("Exited before prompting: " + received.decode(errors="replace"))
            received += chunk
        Path(path).write_text(contents)
        os.write(master, reply.encode())
        output, _ = child.communicate(timeout=20)
    finally:
        if child.poll() is None:
            child.kill()
            child.communicate()
        os.close(master)
    sys.stdout.buffer.write(received + output)
    sys.exit(child.returncode)
' "$@"
}


deploy_cases() {
    deploy=$scripts/registry/deploy.sh
    clear_logs
    KS_REGISTRY_HOST='' reject 'KS_REGISTRY_HOST does not match' sh "$deploy" staging
    test ! -s "$WRANGLER_LOG"
    test ! -s "$CURL_LOG"
    reject 'Usage:' sh "$deploy" staging --recover
    test ! -s "$WRANGLER_LOG"
    test ! -s "$CURL_LOG"

    sh "$deploy" staging > result
    grep -F "wrangler: $KS_WRANGLER" result
    grep -F "curl: $KS_CURL" result
    grep -F 'index.js' result
    grep -F 'deploy --dry-run --env staging --outdir ' "$WRANGLER_LOG"
    no_deploy
    test ! -s "$CURL_LOG"

    reject 'type staging to continue' sh "$deploy" staging --yes <<EOF_INPUT
production
EOF_INPUT
    reject 'type staging to continue' sh "$deploy" staging --yes < /dev/null
    grep -F 'Registry health check passed.' result
    grep -F 'Age: 12 seconds' result
    no_deploy
    test -s "$CURL_LOG"

    printf 'staging\n' | HEALTH=frozen reject 'writer is frozen' sh "$deploy" staging --yes
    printf 'staging\n' | HEALTH=recent reject 'hourly job failed' sh "$deploy" staging --yes
    printf 'staging\n' | HEALTH=legacy reject 'health data' sh "$deploy" staging --yes
    printf 'staging\n' | HEALTH=unreachable reject 'health is unreachable' sh "$deploy" staging --yes
    printf 'staging\n' | HEALTH=http-error reject 'health responded' sh "$deploy" staging --yes --first
    printf 'staging\n' | reject 'health responded' sh "$deploy" staging --yes --first
    no_deploy

    clear_logs
    DIRTY_TREE='?? changed' reject 'Git tree is dirty' sh "$deploy" staging
    reject 'production requires main' sh "$deploy" production
    UNPUSHED=1 reject 'HEAD is not on a remote' sh "$deploy" staging
    test ! -s "$WRANGLER_LOG"

    clear_logs
    KS_GIT="$scratch/bin/git" TEST_BRANCH=main REMOTE_MAIN=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
        reject 'HEAD does not match origin main' sh "$deploy" production --yes --skip-staging-gate
    TEST_BRANCH=main REMOTE_ERROR=1 reject 'Could not read origin main' \
        sh "$deploy" production --yes --skip-staging-gate
    test ! -s "$WRANGLER_LOG"

    CHANGE_CHECKOUT="$scratch/changed-after-health" reject 'Git checkout changed' \
        sh "$deploy" staging --yes < /dev/null
    no_deploy
    test -f "$scratch/changed-after-health"

    clear_logs
    marker=$scratch/untracked-after-health
    DIRTY_AFTER_HEALTH=$marker UNTRACKED_MARKER=$marker \
        reject 'The Git checkout changed during the dry run.' sh "$deploy" staging --yes < /dev/null
    test -f "$marker"
    no_deploy

    marker=$scratch/changed-at-prompt
    answer=$(printf 'staging\n.')
    PROMPT_CHECKOUT=$marker reject 'The Git checkout changed during the dry run.' \
        change_at_prompt "$marker" changed "${answer%.}" sh "$deploy" staging --yes
    test -f "$marker"
    no_deploy

    marker=$scratch/untracked-at-prompt
    UNTRACKED_MARKER=$marker reject 'The Git checkout changed during the dry run.' \
        change_at_prompt "$marker" changed "${answer%.}" sh "$deploy" staging --yes
    test -f "$marker"
    no_deploy

    clear_logs
    HEALTH=frozen reject 'recover staging to continue' sh "$deploy" staging --yes --recover < /dev/null
    grep -F 'skipping the health gate for recovery' result
    printf 'staging\n' | reject 'recover staging to continue' sh "$deploy" staging --yes --recover
    no_deploy
    test ! -s "$CURL_LOG"

    printf 'recover staging\n' | HEALTH=frozen sh "$deploy" staging --yes --recover > result 2>&1
    grep -x 'deploy --env staging' "$WRANGLER_LOG"
    test ! -s "$CURL_LOG"

    clear_logs
    DIRTY_TREE='?? changed' reject 'Git tree is dirty' sh "$deploy" staging --yes --recover
    reject 'requires main' sh "$deploy" production --yes --recover
    TEST_BRANCH=main reject 'KS_STAGING_PROVEN' sh "$deploy" production --yes --recover
    TEST_BRANCH=main REMOTE_MAIN=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
        reject 'HEAD does not match origin main' sh "$deploy" production --yes --recover --skip-staging-gate
    reject 'Usage:' sh "$deploy" staging --yes --first --recover
    no_deploy

    printf 'production\n' | TEST_BRANCH=main reject 'KS_STAGING_PROVEN' sh "$deploy" production --yes
    printf 'production\n' | TEST_BRANCH=main KS_STAGING_PROVEN=wrong \
        reject 'KS_STAGING_PROVEN' sh "$deploy" production --yes
    no_deploy
    printf 'production\n' | TEST_BRANCH=main KS_STAGING_PROVEN=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
        sh "$deploy" production --yes > result
    grep -x 'deploy --env production' "$WRANGLER_LOG"

    clear_logs
    printf 'production\n' | TEST_BRANCH=main HEALTH=old \
        sh "$deploy" production --yes --skip-staging-gate > result 2>&1
    grep -F 'warning: skipping the staging gate' result
    grep -x 'deploy --env production' "$WRANGLER_LOG"
    grep -F 'hourly job failed' result

    clear_logs
    printf 'staging\n' | HEALTH=paused sh "$deploy" staging --yes > result 2>&1
    grep -F 'kill switch on (invalid value)' result
    grep -x 'deploy --env staging' "$WRANGLER_LOG"

    clear_logs
    printf 'staging\n' | HEALTH=unreachable sh "$deploy" staging --yes --first > result 2>&1
    grep -F 'warning: skipping the health check' result
    grep -x 'deploy --env staging' "$WRANGLER_LOG"
}


with_tty() {
    python3 -c '
import os, pty, subprocess, sys
master, slave = pty.openpty()
with subprocess.Popen(sys.argv[2:], stdin=slave, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as child:
    os.close(slave)
    os.write(master, sys.argv[1].encode())
    try:
        output, _ = child.communicate(timeout=20)
    except subprocess.TimeoutExpired:
        child.kill()
        child.communicate()
        raise
    finally:
        os.close(master)
    sys.stdout.buffer.write(output)
    sys.exit(child.returncode)
' "$@"
}

bootstrap_cases() {
    bootstrap=$scripts/registry/bootstrap.sh
    clear_logs
    sh "$bootstrap" staging > result
    grep -F 'r2 bucket create knacksack-registry-staging' result
    grep -F 'custom domain' result
    grep -F 'ceremony.sh' result
    grep -F 'publish-keys.sh' result
    test ! -s "$WRANGLER_LOG"

    printf 'staging\n' | reject 'requires a terminal' sh "$bootstrap" staging --yes
    with_input=$(printf 'production\n.')
    reject 'type staging to continue' with_tty "${with_input%.}" sh "$bootstrap" staging --yes
    test ! -s "$WRANGLER_LOG"

    cp "$config" "$scratch/bootstrap-config.json"
    with_input=$(printf 'staging\nfixture-token\nfixture-secret\n.')
    reject 'Worker configuration changed' change_at_prompt "$config" '{}' "${with_input%.}" \
        sh "$bootstrap" staging --yes
    test ! -s "$WRANGLER_LOG"
    mv "$scratch/bootstrap-config.json" "$config"

    with_input=$(printf 'production\nfixture-token\nfixture-secret\n.')
    BUCKET_RESULT=exists with_tty "${with_input%.}" sh "$bootstrap" production --yes > result
    grep -F 'already exists' result
    printf '%s\n'         'r2 bucket create knacksack-registry-production --env production'         'secret put GITHUB_API_TOKEN --env production'         'secret put OAUTH_CLIENT_SECRET --env production' > expected
    diff -u expected "$WRANGLER_LOG"
    if grep -q 'fixture-' result; then
        echo 'A secret reached the output' >&2
        exit 1
    fi

    clear_logs
    with_input=$(printf 'staging\n.')
    BUCKET_RESULT=denied reject 'Permission denied' with_tty "${with_input%.}" sh "$bootstrap" staging --yes
    test "$(wc -l < "$WRANGLER_LOG" | tr -d ' ')" -eq 1
}


publish_keys_cases() {
    publish=$scripts/registry/publish-keys.sh
    candidate="$scratch/local keys.json"
    printf '%s\n' '{"serial":2}' > "$candidate"
    clear_logs
    reject 'Set KS_REGISTRY_ROOT_KEYS' sh "$publish" staging "$candidate"
    test ! -s "$TOOLS_LOG"
    KS_REGISTRY_ROOT_KEYS='primary:fixture-root secondary:fixture-root'
    export KS_REGISTRY_ROOT_KEYS

    VERIFY_KEYS_EXIT=1 reject 'registry keys expired' sh "$publish" staging "$candidate"
    test ! -s "$CURL_LOG"
    test ! -s "$WRANGLER_LOG"
    LIVE_KEYS='{"serial":2}' reject 'higher than live serial' sh "$publish" staging "$candidate"
    LIVE_KEYS='{"serial":3}' reject 'higher than live serial' sh "$publish" staging "$candidate"
    LIVE_KEYS='{"serial":"2"}' reject 'Could not read the live keys serial' sh "$publish" staging "$candidate"
    LIVE_KEYS=broken reject 'HTTP 503' sh "$publish" staging "$candidate"
    sh "$publish" staging "$candidate" > result 2>&1
    grep -F 'Use --yes' result
    printf 'production\n' | reject 'type staging to continue' sh "$publish" staging "$candidate" --yes
    test ! -s "$WRANGLER_LOG"

    answer=$(printf 'staging\n.')
    reject 'keys.json changed while waiting for confirmation' \
        change_at_prompt "$candidate" '{"serial":3}' "${answer%.}" sh "$publish" staging "$candidate" --yes
    test ! -s "$WRANGLER_LOG"
    printf '%s\n' '{"serial":2}' > "$candidate"

    live=$scratch/live-list-at-prompt.json
    printf '%s\n' '{"serial":1}' > "$live"
    LIVE_KEYS=changing LIVE_KEYS_FILE=$live reject 'Live keys list changed while waiting for confirmation' \
        change_at_prompt "$live" '{"serial":2}' "${answer%.}" sh "$publish" staging "$candidate" --yes
    test ! -s "$WRANGLER_LOG"

    printf 'staging\n' | VERIFY_KEYS_EXIT=3 LIVE_KEYS='{"serial":1}'         sh "$publish" staging "$candidate" --yes > result
    grep -F '4 days left' result
    grep -E '^r2 object put knacksack-registry-staging/v1/keys.json --file .*/keys.json --content-type application/json --remote --env staging$' "$WRANGLER_LOG"

    clear_logs
    KS_REGISTRY_ROOT_KEYS='primary:production-root secondary:production-root' LIVE_KEYS=unreachable \
        reject 'requires --live-list-unreachable' sh "$publish" production "$candidate" --yes < /dev/null
    test ! -s "$WRANGLER_LOG"
    KS_REGISTRY_ROOT_KEYS='primary:production-root secondary:production-root' LIVE_KEYS=unreachable \
        reject 'type production to continue' \
        sh "$publish" production "$candidate" --yes --live-list-unreachable < /dev/null
    grep -F 'warning: live keys.json is unreachable' result
    test ! -s "$WRANGLER_LOG"
    printf 'production\n' | KS_REGISTRY_ROOT_KEYS='primary:production-root secondary:production-root' LIVE_KEYS=unreachable \
        sh "$publish" production "$candidate" --yes --live-list-unreachable > result 2>&1
    grep -F 'warning: live keys.json is unreachable' result
    grep -F 'r2 object put knacksack-registry-production/v1/keys.json' "$WRANGLER_LOG"

}


kill_switch_cases() {
    kill_switch=$scripts/registry/kill-switch.sh
    clear_logs
    sh "$kill_switch" status staging > result
    grep -F 'Age: 12 seconds' result
    grep -F 'Publishes are enabled.' result
    HEALTH=frozen sh "$kill_switch" status staging > result
    grep -F 'Publishes are enabled.' result
    HEALTH=paused sh "$kill_switch" status staging > result
    grep -F 'Publishes are paused.' result
    HEALTH=http-error reject 'health data' sh "$kill_switch" status staging
    HEALTH=unreachable reject 'could not read registry health' sh "$kill_switch" status staging
    test ! -s "$WRANGLER_LOG"

    printf 'production\n' | reject 'type staging to continue' sh "$kill_switch" on staging
    reject 'type staging to continue' sh "$kill_switch" off staging < /dev/null
    test ! -s "$WRANGLER_LOG"
    printf 'staging\n' | sh "$kill_switch" on staging > result
    printf 'production\n' | sh "$kill_switch" off production > result
    printf '%s\n' 'secret put KILL_SWITCH --env staging' 'secret delete KILL_SWITCH --env production' > expected
    diff -u expected "$WRANGLER_LOG"
}


backup_cases() {
    backup=$scripts/registry/backup.sh
    PUBLIC_FILES=$scratch/public
    BACKUP_TEST_DEST="$scratch/backup destination"
    export PUBLIC_FILES BACKUP_TEST_DEST
    mkdir -p "$PUBLIC_FILES/v1/p/owner" "$PUBLIC_FILES/v1/s" "$BACKUP_TEST_DEST"
    pkg=v1/p/owner/package.jsonl
    hint=v1/s/package.json
    printf '%s\n' '{"package":"owner/package"}' > "$PUBLIC_FILES/$pkg"
    printf '%s\n' '{"short":"package"}' > "$PUBLIC_FILES/$hint"
    printf '%s\n' '{"serial":2}' > "$PUBLIC_FILES/v1/keys.json"
    make_snapshot() {
        pkg_hash=$(shasum -a 256 < "$PUBLIC_FILES/$pkg" | cut -d ' ' -f 1)
        hint_hash=$(shasum -a 256 < "$PUBLIC_FILES/$hint" | cut -d ' ' -f 1)
        pkg_len=$(wc -c < "$PUBLIC_FILES/$pkg" | tr -d ' ')
        hint_len=$(wc -c < "$PUBLIC_FILES/$hint" | tr -d ' ')
        printf '{"v":1,"files":{"%s":{"sha256":"%s","len":%s},"%s":{"sha256":"%s","len":%s}}}\n'             "$1" "$pkg_hash" "$pkg_len" "$hint" "$hint_hash" "$hint_len" > "$PUBLIC_FILES/v1/snapshot.json"
        snapshot_hash=$(shasum -a 256 < "$PUBLIC_FILES/v1/snapshot.json" | cut -d ' ' -f 1)
        printf '{"snapshot_digest":"sha256:%s"}\n' "$snapshot_hash" > "$PUBLIC_FILES/v1/meta.json"
    }
    make_snapshot "$pkg"
    clear_logs
    reject 'inside a Git work tree' sh "$backup" staging "$scratch/inside-git"
    test ! -e "$scratch/inside-git"
    test ! -s "$CURL_LOG"

    output=$BACKUP_TEST_DEST/staging-20261221T121500Z
    printf '{"snapshot_digest":"sha256:wrong"}\n' > "$PUBLIC_FILES/v1/meta.json"
    LIVE_KEYS='file' reject 'Snapshot SHA-256 mismatch' sh "$backup" staging "$BACKUP_TEST_DEST"
    test ! -e "$output"
    test ! -e "$output.partial"
    test ! -s "$WRANGLER_LOG"

    make_snapshot "$pkg"
    check_limited_snapshot() {
        snapshot_hash=$(shasum -a 256 < "$PUBLIC_FILES/v1/snapshot.json" | cut -d ' ' -f 1)
        printf '{"snapshot_digest":"sha256:%s"}\n' "$snapshot_hash" > "$PUBLIC_FILES/v1/meta.json"
        LIVE_KEYS='file' reject 'invalid snapshot entries' sh "$backup" staging "$BACKUP_TEST_DEST"
        test ! -e "$output.partial"
        test ! -s "$WRANGLER_LOG"
    }
    jq '.files[].len = 16777217' "$PUBLIC_FILES/v1/snapshot.json" > "$scratch/large-snapshot"
    mv "$scratch/large-snapshot" "$PUBLIC_FILES/v1/snapshot.json"
    check_limited_snapshot

    jq -n '{v:1, files: (reduce range(10001) as $i
        ({}; .["v1/p/owner/\($i).jsonl"] = {sha256: ("0" * 64), len:1}))}' > "$PUBLIC_FILES/v1/snapshot.json"
    check_limited_snapshot

    jq -n '{v:1, files: (reduce range(33) as $i
        ({}; .["v1/p/owner/\($i).jsonl"] = {sha256: ("0" * 64), len:16777216}))}' > "$PUBLIC_FILES/v1/snapshot.json"
    check_limited_snapshot

    make_snapshot "$pkg"
    LIVE_KEYS='file' CORRUPT_FILE=$pkg reject 'SHA-256 mismatch'         sh "$backup" staging "$BACKUP_TEST_DEST" --date 2026-12-21
    test ! -e "$output"
    test ! -s "$WRANGLER_LOG"
    make_snapshot 'v1/p/../../escaped'
    LIVE_KEYS='file' reject 'invalid snapshot entries' sh "$backup" staging "$BACKUP_TEST_DEST"
    test ! -e "$output"
    test ! -s "$WRANGLER_LOG"

    make_snapshot "$pkg"
    LIVE_KEYS='file' sh "$backup" staging "$BACKUP_TEST_DEST" --date 2026-12-21 > result
    for key in "$pkg" "$hint" v1/meta.json v1/snapshot.json v1/keys.json; do
        diff -u "$PUBLIC_FILES/$key" "$output/$key"
    done
    test -f "$output/_state/2026-12-21.json"
    test ! -e "$output.partial"
    grep -E -- '--max-filesize 16777216 .*v1/snapshot.json' "$CURL_LOG"
    grep -E -- '--max-filesize [1-9][0-9]* .*v1/p/owner/package.jsonl' "$CURL_LOG"
    grep -F "$output.partial/_state/.download" "$WRANGLER_LOG"
    grep -F 'r2 object get knacksack-registry-staging/_state/2026-12-21.json --remote' "$WRANGLER_LOG"
    reject 'Backup destination exists' sh "$backup" staging "$BACKUP_TEST_DEST"

    clear_logs
    LIVE_KEYS='file' DO_BACKUP=previous sh "$backup" production "$BACKUP_TEST_DEST" > result
    test "$(wc -l < "$WRANGLER_LOG" | tr -d ' ')" -eq 2
    grep -F 'r2 object get knacksack-registry-production/_state/' "$WRANGLER_LOG"
    reject 'date must be YYYY-MM-DD' sh "$backup" staging "$BACKUP_TEST_DEST" --date '../2026-12-21'
}


if [ "$#" -eq 0 ]; then
    environment_cases
    deploy_cases
    bootstrap_cases
    publish_keys_cases
    kill_switch_cases
    backup_cases
else
    KS_REGISTRY_TOOLS=$1
    KS_REGISTRY_KEYS_DIR=$2
    export KS_REGISTRY_TOOLS KS_REGISTRY_KEYS_DIR

    clear_logs
    printf 'staging\n' | sh "$scripts/registry/ceremony.sh" init staging > result
    keys_dir=$KS_REGISTRY_KEYS_DIR/staging
    root_public=$(cat "$keys_dir/staging-root.pub")
    KS_REGISTRY_ROOT_KEYS=staging-root:${root_public#ed25519-public:}
    export KS_REGISTRY_ROOT_KEYS
    jq --arg public "${root_public#ed25519-public:}" '
        .env.staging.vars.SERVICE_CONFIG_OVERLAY =
            ("deployment_id = \"staging\"\noidc_audience = \"knacksack-registry-staging\"\n[root_keys]\nstaging-root = " + ($public | @json))
    ' "$config" > "$config.next"
    mv "$config.next" "$config"

    printf 'staging\n' | sh "$scripts/registry/publish-keys.sh" staging "$keys_dir/keys.json" --yes > result
    grep -F 'r2 object put knacksack-registry-staging/v1/keys.json' "$WRANGLER_LOG"
    clear_logs

    old_start=2025-01-01T00:00:00Z
    old_end=2025-02-01T00:00:00Z
    KS_REGISTRY_TOOLS_TEST_CLOCK=1 "$KS_REGISTRY_TOOLS" sign-keys \
        --root-seed "$keys_dir/staging-root.seed" --root-id staging-root \
        --initial --serial 1 --expires-at "$old_end" --now "$old_start" \
        --online "staging-online-1:$keys_dir/staging-online-1.pub:$old_start:$old_end" \
        --out "$keys_dir/expired.json" > result
    printf 'staging\n' | reject 'registry keys expired at' \
        sh "$scripts/registry/publish-keys.sh" staging "$keys_dir/expired.json" --yes

    jq '.serial += 1' "$keys_dir/keys.json" > "$keys_dir/tampered.json"
    printf 'staging\n' | reject 'invalid registry root signature' \
        sh "$scripts/registry/publish-keys.sh" staging "$keys_dir/tampered.json" --yes
    test ! -s "$WRANGLER_LOG"
    test ! -s "$CURL_LOG"
fi
