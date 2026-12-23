#!/bin/sh
# Measure Linux launch overhead with identical inputs and alternating pair order.
set -eu

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
binary=${1:-"$repo/target/release/ks"}
runs=${2:-100}
case $runs in
    ''|*[!0-9]*) runs=0 ;;
esac
if [ "$(uname -s)" != Linux ] || [ "$runs" -lt 1 ] || [ ! -x "$binary" ]; then
    printf 'Usage on Linux: %s [path-to-ks] [positive-launch-count]\n' "$0" >&2
    exit 2
fi
case $binary in
    /*) ;;
    *) binary=$PWD/$binary ;;
esac

scratch=$(mktemp -d /tmp/ks-sandbox-latency.XXXXXXXX)
trap 'rm -rf "$scratch"' EXIT
printf 'HOME=%s/home\n' "$scratch"
printf 'Kernel %s (%s). %s paired launches per case.\n' "$(uname -r)" "$(uname -m)" "$runs"
mkdir "$scratch/home" "$scratch/plugin"
cd "$scratch/plugin"
# shellcheck disable=SC2016
printf '%s\n' 'IFS= read -r line' 'printf "%s\n" "$line"' > hook.sh
printf '%s\n' 'sandbox latency fixture' > stdin.txt
powers=$(printf '%s' '{"fs":{"read":[],"write":[]},"net":[],"env":[],"exec":[]}' |
    base64 | tr '+/' '-_' | tr -d '=\n')

launch() {
    env -i "HOME=$scratch/home" "PATH=$PATH" \
        "KNACKSACK_STATE_DIR=$scratch/state" "KNACKSACK_CACHE_DIR=$scratch/cache" \
        "CLAUDE_PLUGIN_ROOT=$scratch/plugin" "$@" < stdin.txt > /dev/null
}

measure() (
    label=$1
    shift
    launch "$@"
    launch "$binary" exec --powers "$powers" --part "latency:$label" -- "$@"
    index=1
    while [ "$index" -le "$runs" ]; do
        # GNU date supplies nanosecond resolution. Subtract in milliseconds below.
        start=$(date +%s.%N)
        if [ "$((index % 2))" -eq 0 ]; then
            launch "$binary" exec --powers "$powers" --part "latency:$label" -- "$@"
            middle=$(date +%s.%N)
            launch "$@"
            order=-1
        else
            launch "$@"
            middle=$(date +%s.%N)
            launch "$binary" exec --powers "$powers" --part "latency:$label" -- "$@"
            order=1
        fi
        end=$(date +%s.%N)
        printf '%s %s %s %s\n' "$start" "$middle" "$end" "$order"
        index=$((index + 1))
    done > "$scratch/times"
    awk '{ printf "%.6f\n", ($3 - $2 - ($2 - $1)) * $4 * 1000 }' "$scratch/times" |
        sort -n | awk -v label="$label" '
            { sample[NR] = $1 }
            END {
                median = (sample[int((NR + 1) / 2)] + sample[int((NR + 2) / 2)]) / 2
                printf "%-12s %+8.3f %+8.3f %+8.3f\n",
                    label, median, sample[int((9 * NR + 9) / 10)], sample[NR]
            }'
)

printf 'Paired added time (ms)\n'
printf '%-12s %8s %8s %8s\n' Program median p90 max
measure true /bin/true
measure sh-hook /bin/sh ./hook.sh
