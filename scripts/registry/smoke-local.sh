#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
scratch="$root/docs/superpowers/registry-live"
config="$root/crates/registry-worker/wrangler.jsonc"
umask 077
runs="$scratch/smoke-runs"
mkdir -p "$scratch/tmp" "$runs"
if ! mkdir "$runs/active"; then
    printf 'A local smoke run holds the lock at %s.\n' "$runs/active" >&2
    printf 'If the run has stopped, clear the empty lock directory with: rmdir "%s"\n' "$runs/active" >&2
    exit 1
fi
run=
transcript="$scratch/smoke-local.txt"
base_port=${SMOKE_PORT:-18771}
pid=
export TMPDIR="$scratch/tmp"
export WRANGLER_SEND_METRICS=false CI=1 NO_COLOR=1
export CLOUDFLARE_CF_FETCH_ENABLED=false CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV=false
export CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$scratch/target}"

if [ -z "${SMOKE_WRANGLER:-}" ]; then
    SMOKE_WRANGLER=wrangler
fi

stop() {
    if [ -n "$pid" ]; then
        kill "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
        pid=
    fi
}
cleanup() {
    stop
    if [ -n "$run" ]; then
        if [ -f "$run/.dev.vars.staging" ]; then
            : > "$run/.dev.vars.staging"
        fi
        if [ -f "$run/signing-key.der" ]; then
            : > "$run/signing-key.der"
        fi
    fi
    rmdir "$runs/active"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

note() {
    printf '%s\n' "$*" | tee -a "$transcript"
}
fail() {
    note "FAIL: $*"
    exit 1
}

# Only remove the exact previous directory recorded by this script.
if [ -f "$runs/previous" ]; then
    IFS= read -r previous < "$runs/previous" || previous=
    if printf '%s\n' "$previous" | grep -Eq '^run\.[A-Za-z0-9]{8}$' &&
        [ -d "$runs/$previous" ] && [ ! -L "$runs/$previous" ]; then
        rm -rf -- "${runs:?}/${previous:?}"
    fi
fi
run=$(mktemp -d "$runs/run.XXXXXXXX")
basename "$run" > "$runs/previous"

: > "$transcript"
note 'Building the Worker with the locked release build.'
if ! (
    cd "$root/crates/registry-worker"
    worker-build --release --no-opt --out-dir "$scratch/build" -- --locked
) > "$run/build.log" 2>&1; then
    fail "build failed, see $run/build.log"
fi

seed=$(openssl rand -base64 32)
api=$(openssl rand -hex 32)
oauth=$(openssl rand -hex 32)
printf 'ONLINE_KEY_SEED=%s\nGITHUB_API_TOKEN=%s\nOAUTH_CLIENT_SECRET=%s\n' "$seed" "$api" "$oauth" > "$run/.dev.vars.staging"
# PKCS#8 wraps the raw Ed25519 seed for the local signing fixture.
{
    printf '\060\056\002\001\000\060\005\006\003\053\145\160\004\042\004\040'
    printf '%s\n' "$seed" | openssl base64 -d
} > "$run/signing-key.der"
unset seed api oauth
public=$(openssl pkey -in "$run/signing-key.der" -inform DER -pubout -outform DER |
    tail -c 32 | openssl base64 -A)
[ "${#public}" -eq 44 ] || fail 'could not create the local signing fixture'

# Point all outbound GitHub traffic at a closed loopback port.
sed '/^[[:space:]]*\/\//d' "$config" |
    jq --arg main "$scratch/build/index.js" --arg public "$public" '
        .main = $main | del(.build)
        | .env.staging.vars |= (
            .ONLINE_KEY_ID = "smoke-key" | .OAUTH_CLIENT_ID = "smoke-client"
            | .SERVICE_CONFIG_OVERLAY += ("\n[operator_keys]\nsmoke-key = " + ($public | @json))
            | .GITHUB_API_BASE = "https://127.0.0.1:1"
            | .GITHUB_JWKS_URL = "https://127.0.0.1:1/keys"
            | .GITHUB_ARCHIVE_ORIGIN = "https://127.0.0.1:1"
        )
    ' > "$run/wrangler.jsonc"

start() {
    # Use separate cache keys for the fresh, seeded and paused page checks.
    port=$((base_port + $2))
    url="http://127.0.0.1:$port"
    WRANGLER_LOG=info WRANGLER_LOG_PATH="$run/wrangler-logs" "$SMOKE_WRANGLER" dev \
        --config "$run/wrangler.jsonc" --local --env staging \
        --ip 127.0.0.1 --port "$port" --inspector-port 0 \
        --persist-to "$run/state" > "$run/dev-$1.log" 2>&1 &
    pid=$!
    attempts=0
    until curl --silent --fail --output /dev/null --max-time 1 "$url/"; do
        kill -0 "$pid" 2>/dev/null || fail "Wrangler exited, see $run/dev-$1.log"
        attempts=$((attempts + 1))
        [ "$attempts" -lt 80 ] || fail "Wrangler start timed out, see $run/dev-$1.log"
        sleep 0.25
    done
}

request() {
    method=$1
    path=$2
    expected=$3
    shift 3
    : > "$run/body"
    code=$(curl --silent --show-error --path-as-is --max-time 20 \
        --request "$method" --dump-header "$run/headers" --output "$run/body" \
        --write-out '%{http_code}' "$@" "$url$path") || fail "$method $path request failed"
    case "$expected:$code" in
        "health:200" | "health:503" | "lying:400" | "lying:413" | "$code:$code") ;;
        *) fail "$method $path returned $code, expected $expected" ;;
    esac
    note "$method $path returned $code"
}

header() {
    tr -d '\r' < "$run/headers" | grep -Fxi "$1" >/dev/null || fail "missing header $1"
}

kind() {
    jq -e --arg kind "$1" '.status == "error" and .error.kind == $kind and (.error.message | type == "string")' \
        "$run/body" >/dev/null || fail "expected error kind $1"
}

start normal 0
for page in / /status; do
    request GET "$page" 200
    header 'Content-Type: text/html; charset=utf-8'
    header "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    header 'X-Content-Type-Options: nosniff'
    header 'Referrer-Policy: no-referrer'
    header 'Cache-Control: public, max-age=60'
    header 'Strict-Transport-Security: max-age=31536000'
    grep -q '<html lang="en">' "$run/body" || fail "$page is missing its document"
done
request GET /.well-known/security.txt 200
grep -q '^Contact: mailto:security@example.org$' "$run/body" || fail 'security contact is missing'
request GET /robots.txt 200
request GET /v1/meta.json 404
kind not_found
request GET /v1/health health
header 'Cache-Control: public, max-age=30'
header 'X-Content-Type-Options: nosniff'
jq -e '
    .deployment_id == "staging" and (.frozen | type == "boolean") and .paused == false
    and ((.status == "ok" and .reason == null)
         or (.status == "attention" and (.reason | type == "string")))
    and has("resign_age_hours") and has("last_cron_failure")
' "$run/body" >/dev/null || fail 'unexpected health response'

# Use the status cache as an independent probe for what local Wrangler exposes.
request GET '/status?cache-probe=1' 200
cache_observation=none
if tr -d '\r' < "$run/headers" | grep -Fxi 'CF-Cache-Status: HIT' >/dev/null; then
    cache_observation=hit
elif grep -Ei '^Age: [0-9]+' "$run/headers" >/dev/null; then
    cache_observation=age
fi
request GET '/v1/health?cache-probe=1' health
header 'Cache-Control: public, max-age=30'
case "$cache_observation" in
    hit) header 'CF-Cache-Status: HIT' ;;
    age) grep -Ei '^Age: [0-9]+' "$run/headers" >/dev/null || fail 'second health response missed the cache' ;;
    none) note 'Local Wrangler did not expose a cache hit header. Native tests cover the health cache key and header.' ;;
esac
note "Health cache probe: $cache_observation"

publish='{"repo":"owner/package","tag":"v1.0.0","commit":"0000000000000000000000000000000000000000"}'
request POST /v1/publish 401 --header 'Content-Type: application/json' --data "$publish"
kind invalid_credentials
dd if=/dev/zero of="$run/large" bs=1048576 count=5 2>/dev/null
request POST /v1/publish 413 --limit-rate 32K --header "Expect: 100-continue" --data-binary "@$run/large"
kind request_body_limit
dd if=/dev/zero of="$run/oversized" bs=1024 count=65 2>/dev/null
request POST /v1/publish lying --header 'Content-Length: 10' --data-binary "@$run/oversized"
request POST /v1/publish 413 --header 'Transfer-Encoding: chunked' --data-binary "@$run/oversized"
kind request_body_limit
request GET '/v1/../_state/x' 404
request GET '/v1/%2e%2e/_state/x' 404
request GET /internal/status 404
request POST /cron 404
request OPTIONS /v1/publish 405
header 'Allow: POST'
request HEAD /v1/health 405 --head
header 'Allow: GET'
request GET '/cdn-cgi/local/scheduled?cron=0%204%20*%20*%20*' 200

stop
jq -n --arg public "$public" '{
    v: 1, serial: 1, expires_at: "2099-01-01T00:00:00Z",
    signature: {key_id: "fixture-root", value: "fixture"},
    keys: [{key_id: "smoke-key", public: $public, not_before: "2020-01-01T00:00:00Z", not_after: "2099-01-01T00:00:00Z"}]
}' > "$run/keys.json"
printf '%s\n' 'private fixture' > "$run/private.txt"
put_local() {
    "$SMOKE_WRANGLER" r2 object put "knacksack-registry-staging/$1" \
        --local --env staging --config "$run/wrangler.jsonc" --persist-to "$run/state" \
        --file "$2" >> "$run/seed.log" 2>&1 || fail "could not seed local R2 at $1"
}
put_local v1/keys.json "$run/keys.json"
put_local _state/fixture.json "$run/private.txt"
start populated 1
request GET /v1/keys.json 200
header 'Content-Type: application/json; charset=utf-8'
header 'Cache-Control: public, max-age=300'
etag=$(tr -d '\r' < "$run/headers" | sed -n 's/^[Ee][Tt][Aa][Gg]: *//p')
[ -n "$etag" ] || fail 'missing R2 ETag'
request GET /v1/keys.json 304 --header "If-None-Match: $etag"
[ ! -s "$run/body" ] || fail '304 included a body'
request HEAD /v1/keys.json 200 --head
header "ETag: $etag"
request GET /_state/fixture.json 404
request GET /status 200
grep -q 'smoke-key' "$run/body" || fail 'status is missing the R2 signing key ID'
grep -q 'daily: keys_unavailable at ' "$run/body" || fail 'status is missing the persisted cron failure'
request GET /v1/health 503
jq -e '.reason == "daily job failed" and .last_cron_failure.job == "daily"
    and .last_cron_failure.kind == "keys_unavailable"
    and (.last_cron_failure.at | type == "string")' \
    "$run/body" >/dev/null || fail 'health is missing the persisted daily failure'

stop
printf 'KILL_SWITCH=invalid-smoke-value\n' >> "$run/.dev.vars.staging"
start paused 2
request GET /v1/health 503
jq -e '.paused == true and .status == "attention" and (.reason | type == "string")' \
    "$run/body" >/dev/null || fail 'health is missing the paused state'

for action in publish yank unyank; do
    request POST "/v1/$action" 503 --header 'Content-Type: application/json' \
        --header 'Authorization: Bearer unverified' --data "$publish"
    kind publish_disabled
done

issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)
nonce=$(openssl rand -hex 16)
digest=$(printf '{}' | openssl dgst -sha256 -r | awk '{print $1}')
printf 'knacksack-operator-v1\nstaging\nunfreeze\n%s\n%s\n%s\n' "$issued" "$nonce" "$digest" > "$run/operator.msg"
signature=$(openssl pkeyutl -sign -rawin -inkey "$run/signing-key.der" -keyform DER \
    -in "$run/operator.msg" | openssl base64 -A)
jq -n --arg issued "$issued" --arg nonce "$nonce" --arg signature "$signature" \
    '{action:"unfreeze",issued_at:$issued,nonce:$nonce,body:"{}",signatures:[{key_id:"smoke-key",value:$signature}]}' > "$run/operator.json"
request POST /v1/operator/unfreeze 200 --header 'Content-Type: application/json' --data-binary "@$run/operator.json"

request GET '/cdn-cgi/local/scheduled?cron=17%20*%20*%20*%20*' 200
request GET /v1/meta.json 200
jq -e '.serial == 1' "$run/body" >/dev/null || fail 'hourly resign did not recover missing metadata'
request GET /status 200
grep -q 'Last cron failure</dt><dd>none</dd>' "$run/body" || fail 'hourly resign did not clear the daily resign failure'
request GET '/cdn-cgi/local/scheduled?cron=0%204%20*%20*%20*' 200
request GET /v1/meta.json 200
jq -e '.serial == 2' "$run/body" >/dev/null || fail 'daily resign did not refresh the index'
# A fresh local origin observes the recovered cron state without the cached response.
stop
start recovered 3
request GET /status 200
grep -q 'on (invalid value)' "$run/body" || fail 'status omitted the kill switch warning'
grep -q 'invalid-smoke-value' "$run/body" && fail 'status exposed the invalid setting'
grep -Eq 'Last successful resign</dt><dd>[0-9]{4}-' "$run/body" || fail 'status omitted the successful resign'
grep -Eq 'Last successful backup</dt><dd>[0-9]{4}-' "$run/body" || fail 'status omitted the successful backup'
grep -q 'Last cron failure</dt><dd>none</dd>' "$run/body" || fail 'status reported a failure after the successful daily run'
grep -Eq 'Last successful hourly run</dt><dd>[0-9]{4}-' "$run/body" || fail 'status omitted the successful hourly run'
request GET /v1/health 503
jq -e '.paused and .reason == "kill switch on (invalid value)" and .last_cron_failure == null
    and .resign_age_hours == 0' "$run/body" >/dev/null || fail 'health did not clear the recovered daily failure'

stop
for log in "$run/dev-normal.log" "$run/dev-populated.log" "$run/dev-paused.log" "$run/dev-recovered.log"; do
    if grep -Ei 'uncaught|\[ERROR\]' "$log" >/dev/null; then
        fail "uncaught Worker error in $log"
    fi
done
note 'Local registry smoke passed.'
