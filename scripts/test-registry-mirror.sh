#!/bin/sh
set -eu

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
scratch=$1
KS_REGISTRY_TOOLS=$2
KS_CURL="$scratch/curl stub"
TMPDIR="$scratch/downloads"
export KS_REGISTRY_TOOLS KS_CURL TMPDIR
mkdir "$TMPDIR"
cd "$scratch"

cat > "$KS_CURL" <<'STUB'
#!/bin/sh
set -eu
output=
url=
for arg do
    case "$arg" in
        --output) next_is_output=yes ;;
        https://example.org/v1/*) url=$arg ;;
        *)
            if [ "${next_is_output:-no}" = yes ]; then
                output=$arg
                next_is_output=no
            fi
            ;;
    esac
done
[ -n "$output" ] && [ -n "$url" ] || exit 2
case "${url##*/}" in
    health)
        if [ "$SCENARIO" = frozen ]; then
            printf '{"status":"error","frozen":true}\n' > "$output"
            exit 22
        fi
        printf '{"status":"ok","frozen":false}\n' > "$output"
        ;;
    meta.json)
        case "$SCENARIO" in
            unreachable) exit 28 ;;
            bad-signature) cp healthy.json "$output" ;;
            bad-snapshot) cp stale.json "$output" ;;
            *) cp "$SCENARIO.json" "$output" ;;
        esac
        if [ "$SCENARIO" = bad-signature ]; then
            jq '.serial = 20' healthy.json > "$output"
        fi
        ;;
    keys.json) cp keys.json "$output" ;;
    snapshot.json)
        cp snapshot.json "$output"
        if [ "$SCENARIO" = bad-snapshot ]; then printf '\n' >> "$output"; fi
        ;;
    *) exit 2 ;;
esac
STUB
chmod +x "$KS_CURL"

check() {
    scenario=$1
    expected=$2
    status=0
    SCENARIO=$scenario sh "$scripts/registry/mirror-check.sh" \
        https://example.org/ pinned-roots.txt state > "$scenario.out" 2>&1 || status=$?
    if [ "$status" -ne "$expected" ]; then
        cat "$scenario.out" >&2
        printf 'Expected %s to exit %s, got %s\n' "$scenario" "$expected" "$status" >&2
        exit 1
    fi
    match=$3
    grep -F "$match" "$scenario.out"
}

check unreachable 1 'could not fetch'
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
check bad-signature 1 'invalid registry metadata signature'
check bad-snapshot 1 'snapshot digest'
check frozen 1 'writer is frozen'
check unreachable 1 'could not fetch'
diff -r before state
test -z "$(ls -A "$TMPDIR")"
printf 'Verified eight mirror scenarios, including two recorded warnings\n'
