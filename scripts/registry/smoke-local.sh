#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
scratch="$root/docs/superpowers/registry-live"
config="$root/crates/registry-worker/wrangler.jsonc"
mkdir -p "$scratch/tmp"
run=$(mktemp -d "$scratch/smoke.XXXXXXXX")
transcript="$scratch/smoke-local.txt"
port=${SMOKE_PORT:-18771}
url="http://127.0.0.1:$port"
pid=
umask 077
export TMPDIR="$scratch/tmp"
export WRANGLER_SEND_METRICS=false CI=1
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
    if [ -f "$run/.dev.vars.staging" ]; then
        : > "$run/.dev.vars.staging"
    fi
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

: > "$transcript"
note 'Building the Worker with the locked release build.'
if ! (
    cd "$root/crates/registry-worker"
    worker-build --release --no-opt --out-dir "$scratch/build" -- --locked
) > "$run/build.log" 2>&1; then
    fail "build failed, see $run/build.log"
fi

# Point all outbound GitHub traffic at a closed loopback port.
sed '/^[[:space:]]*\/\//d' "$config" |
    jq --arg main "$scratch/build/index.js" '
        .main = $main | del(.build)
        | .env.staging.vars |= (
            .ONLINE_KEY_ID = "smoke-key" | .OAUTH_CLIENT_ID = "smoke-client"
            | .GITHUB_API_BASE = "https://127.0.0.1:1"
            | .GITHUB_JWKS_URL = "https://127.0.0.1:1/keys"
            | .GITHUB_ARCHIVE_ORIGIN = "https://127.0.0.1:1"
        )
    ' > "$run/wrangler.jsonc"

seed=$(openssl rand -base64 32)
api=$(openssl rand -hex 32)
oauth=$(openssl rand -hex 32)
printf 'ONLINE_KEY_SEED=%s\nGITHUB_API_TOKEN=%s\nOAUTH_CLIENT_SECRET=%s\n' "$seed" "$api" "$oauth" > "$run/.dev.vars.staging"
unset seed api oauth

start() {
    WRANGLER_LOG=warn WRANGLER_LOG_PATH="$run/wrangler-logs" "$SMOKE_WRANGLER" dev \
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
        "health:200" | "health:503" | "$code:$code") ;;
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

start normal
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
jq -e '.frozen as $f | (.last_consistency | type == "string") and
    (($f == false and .status == "ok") or
     ($f == true and .status == "error" and .error.kind == "index_frozen"))' \
    "$run/body" >/dev/null || fail 'unexpected health response'

publish='{"repo":"owner/package","tag":"v1.0.0","commit":"0000000000000000000000000000000000000000"}'
request POST /v1/publish 401 --header 'Content-Type: application/json' --data "$publish"
kind invalid_credentials
dd if=/dev/zero of="$run/oversized" bs=1024 count=65 2>/dev/null
request POST /v1/publish 413 --data-binary "@$run/oversized"
kind request_body_limit
request POST /v1/publish 413 --header 'Transfer-Encoding: chunked' --data-binary "@$run/oversized"
kind request_body_limit
request GET '/v1/../_state/x' 404
request GET '/v1/%2e%2e/_state/x' 404
request GET /internal/status 404
request POST /cron 404

stop
printf '%s\n' '{"v":1,"serial":1,"expires_at":"2027-03-22T00:00:00Z","signature":{"key_id":"fixture-root","value":"fixture"},"keys":[{"key_id":"smoke-key","public":"fixture","not_before":"2026-01-01T00:00:00Z","not_after":"2027-03-22T00:00:00Z"}]}' > "$run/keys.json"
printf '%s\n' 'private fixture' > "$run/private.txt"
put_local() {
    "$SMOKE_WRANGLER" r2 object put "knacksack-registry-staging/$1" \
        --local --env staging --config "$run/wrangler.jsonc" --persist-to "$run/state" \
        --file "$2" >> "$run/seed.log" 2>&1 || fail "could not seed local R2 at $1"
}
put_local v1/keys.json "$run/keys.json"
put_local _state/fixture.json "$run/private.txt"
start populated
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

stop
printf 'KILL_SWITCH=1\n' >> "$run/.dev.vars.staging"
start paused
request POST /v1/publish 503 --header 'Content-Type: application/json' \
    --header 'Authorization: Bearer unverified' --data "$publish"
kind publish_disabled
note 'Local registry smoke passed.'
