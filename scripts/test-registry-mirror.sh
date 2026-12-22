#!/bin/sh
set -eu

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
if [ "$#" -eq 0 ]; then
    cd "$scripts/.."
    exec cargo test -p registry-tools --locked --test mirror -- --ignored --nocapture
fi
[ "$#" -eq 2 ] || { echo 'usage: test-registry-mirror.sh [fixture-dir registry-tools]' >&2; exit 1; }
scratch=$1
KS_REGISTRY_TOOLS=$2
KS_CURL="$scratch/curl stub"
TMPDIR="$scratch/downloads"
grep_path=$(command -v grep)
export KS_REGISTRY_TOOLS KS_CURL TMPDIR
mkdir "$TMPDIR"
cd "$scratch"

cat > "$KS_CURL" <<'STUB'
#!/bin/sh
set -eu
if [ "$#" -eq 1 ] && [ "$1" = --version ]; then
    if [ "$SCENARIO" = old-curl ]; then
        printf 'curl 8.3.0\n'
    else
        printf 'curl 8.4.0\n'
    fi
    exit 0
fi
[ "$#" -eq 18 ] || { printf 'unexpected curl arguments\n' >&2; exit 2; }
[ "$1" = -q ] && [ "$3" = --silent ] && [ "$4" = --show-error ] || exit 2
[ "$5" = --max-time ] && [ "$6" = 30 ] || exit 2
[ "$7" = --proto ] && [ "$8" = '=https' ] && [ "$9" = --tlsv1.2 ] || exit 2
failure_mode=$2
shift 9
[ "$1" = --globoff ] && [ "$2" = --max-filesize ] || exit 2
[ "$4" = --write-out ] && [ "$5" = '%{http_code}' ] || exit 2
[ "$6" = --output ] && [ "$8" = -- ] || exit 2
output=$7
case "$9" in
    https://example.org/v1/*) file=${9##*/} ;;
    *) exit 2 ;;
esac
case "$file" in
    snapshot.json) [ "$3" = 16777216 ] ;;
    *) [ "$3" = 65536 ] ;;
esac
case "$file" in
    health)
        [ "$failure_mode" = --fail-with-body ]
        case "$SCENARIO" in
            unreachable-health) exit 28 ;;
            frozen)
                printf '{"status":"error","frozen":true}\n' > "$output"
                printf 503
                exit 22
                ;;
            unhealthy) printf '{"status":"error","frozen":false}\n' > "$output" ;;
            *) printf '{"status":"ok","frozen":false}\n' > "$output" ;;
        esac
        ;;
    meta.json)
        [ "$failure_mode" = --fail ]
        case "$SCENARIO" in
            unreachable) exit 28 ;;
            bad-signature) jq '.serial = 20' healthy.json > "$output" ;;
            bad-snapshot) cp stale.json "$output" ;;
            redirect)
                cp keys-regressed.json "$output"
                printf 302
                exit 0
                ;;
            *) cp "$SCENARIO.json" "$output" ;;
        esac
        ;;
    keys.json)
        [ "$failure_mode" = --fail ]
        if [ "$SCENARIO" = keys-regressed ]; then
            cp older-keys.json "$output"
        else
            cp keys.json "$output"
        fi
        ;;
    snapshot.json)
        [ "$failure_mode" = --fail ]
        cp snapshot.json "$output"
        if [ "$SCENARIO" = bad-snapshot ]; then printf '\n' >> "$output"; fi
        ;;
    *) exit 2 ;;
esac
printf 200
STUB
chmod +x "$KS_CURL"

check() {
    scenario=$1
    expected=$2
    message=$3
    url=${4:-https://example.org/}
    if [ "$#" -ge 4 ]; then shift 4; else shift 3; fi
    status=0
    env "$@" SCENARIO="$scenario" /bin/sh "$scripts/registry/mirror-check.sh" \
        "$url" pinned-roots.txt state > "$scenario.out" 2>&1 || status=$?
    if [ "$status" -ne "$expected" ]; then
        cat "$scenario.out" >&2
        printf 'Expected %s to exit %s, got %s\n' "$scenario" "$expected" "$status" >&2
        exit 1
    fi
    if ! "$grep_path" -F "$message" "$scenario.out"; then
        cat "$scenario.out" >&2
        exit 1
    fi
}

check unreachable 1 'could not fetch /v1/meta.json'
check unreachable-health 1 'could not fetch a healthy registry response'
check unhealthy 1 'could not fetch a healthy registry response'
check redirect 1 'unexpected HTTP 302'
check insecure 1 'registry URL must begin with https://' http://example.org
check old-curl 1 'curl 8.4 or newer'
check missing-curl 1 'curl executable not found' '' KS_CURL="$scratch/missing-curl"
check missing-tools 1 'registry-tools executable not found' '' KS_REGISTRY_TOOLS="$scratch/missing-tools"
check missing-jq 1 'jq executable not found' '' PATH="$scratch"
test ! -e state

check healthy 0 'Registry serial 7'
cmp healthy.json state/meta.json
cmp keys.json state/keys.json
cmp snapshot.json state/snapshot.json
check expiring 3 'less than 12 hours'
cmp expiring.json state/meta.json
check stale 3 'older than 30 hours'
cmp stale.json state/meta.json
cp -R state before

check regressed 1 'older than previously seen serial'
check keys-regressed 1 'registry keys serial 1 is older than previously seen serial 2'
check bad-signature 1 'invalid registry metadata signature'
check bad-snapshot 1 'snapshot digest'
check frozen 1 'writer is frozen'
check unreachable 1 'could not fetch /v1/meta.json'
diff -r before state

mkdir outside
mv state/keys.json before-keys.json
ln -s ../outside state/keys.json
check keys-symlink 1 'keys.json may not be a symlink'
test ! -e outside/keys.json
rm state/keys.json
mv before-keys.json state/keys.json
mv state/meta.json before-meta.json
ln -s ../absent.json state/meta.json
check meta-symlink 1 'meta.json may not be a symlink'
test ! -e absent.json
rm state/meta.json
mv before-meta.json state/meta.json
diff -r before state
test -z "$(ls -A "$TMPDIR")"
printf 'Verified 20 mirror checks, including two recorded warnings\n'
