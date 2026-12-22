#!/bin/zsh -f
# macOS-only zsh harness. Measure child startup with identical inputs and a scratch home.
set -euo pipefail
zmodload zsh/datetime

if [[ $OSTYPE != darwin* ]]; then
    print -u2 'This harness requires macOS and zsh.'
    exit 2
fi

repo=${0:A:h:h}
binary=${1:-$repo/target/release/ks}
runs=${2:-100}
if [[ $runs != <1-> || ! -x $binary ]]; then
    print -u2 "Usage: $0 [path-to-ks] [positive-launch-count]"
    exit 2
fi
binary=${binary:A}

scratch=$(mktemp -d /tmp/ks-sandbox-latency.XXXXXXXX)
trap 'rm -rf -- "$scratch"' EXIT
scratch=${scratch:A}
print -r -- "HOME=$scratch/home"
print -r -- 'macOS-only zsh sandbox latency harness'
print -r -- "Source HEAD $(git -C "$repo" rev-parse --short HEAD)"
case $binary in
    */release/*) print -r -- 'Binary profile release' ;;
    */debug/*) print -r -- 'Warning: benchmarking a debug binary; use release for latency comparisons.' ;;
    *) print -r -- 'Warning: binary profile unknown; use release for latency comparisons.' ;;
esac
print -r -- "Logical cores $(/usr/sbin/sysctl -n hw.logicalcpu)"
/usr/bin/uptime
mkdir "$scratch/home" "$scratch/plugin"
cd "$scratch/plugin"
printf '%s\n' 'IFS= read -r line' 'printf "%s\n" "$line"' > hook.sh
printf '%s\n' 'sandbox latency fixture' > stdin.txt

encode_powers() {
    /usr/bin/base64 | tr '+/' '-_' | tr -d '=\n'
}
empty_powers=$(printf '%s' '{"fs":{"read":[],"write":[]},"net":[],"env":[],"exec":[]}' | encode_powers)
net_powers=$(printf '%s' '{"fs":{"read":[],"write":[]},"net":["example.org"],"env":[],"exec":[]}' | encode_powers)

typeset -a isolated
isolated=(/usr/bin/env -i "HOME=$scratch/home" "PATH=$PATH"
    "KNACKSACK_STATE_DIR=$scratch/state" "KNACKSACK_CACHE_DIR=$scratch/cache"
    "CLAUDE_PLUGIN_ROOT=$scratch/plugin")

stats() {
    sort -n | awk '
        { time[NR] = $1 }
        END {
            low = int((NR + 1) / 2)
            high = int((NR + 2) / 2)
            p90 = int((9 * NR + 9) / 10)
            printf "%.3f %.3f %.3f", (time[low] + time[high]) / 2, time[p90], time[NR]
        }'
}

measure() {
    local label=$1
    local powers=$2
    shift 2
    local -a direct wrapped added
    local -F 6 start direct_ms wrapped_ms
    local index
    for (( index = 1; index <= runs; index++ )); do
        start=$EPOCHREALTIME
        if ! "$isolated[@]" "$@" < stdin.txt > /dev/null; then
            print -u2 -- "Direct launch failed for $label."
            return 1
        fi
        direct_ms=$(( 1000 * (EPOCHREALTIME - start) ))
        direct+=("$direct_ms")
        start=$EPOCHREALTIME
        if ! "$isolated[@]" "$binary" exec --powers "$powers" --part "latency:$label" -- "$@" < stdin.txt > /dev/null; then
            print -u2 -- "Sandboxed launch failed for $label."
            return 1
        fi
        wrapped_ms=$(( 1000 * (EPOCHREALTIME - start) ))
        wrapped+=("$wrapped_ms")
        added+=("$(( wrapped_ms - direct_ms ))")
    done
    awk -v label="$label" -v direct="$(printf '%s\n' "$direct[@]" | stats)" \
        -v wrapped="$(printf '%s\n' "$wrapped[@]" | stats)" \
        -v added="$(printf '%s\n' "$added[@]" | stats)" '
        BEGIN {
            split(direct, d, " ")
            split(wrapped, w, " ")
            split(added, a, " ")
            printf "%-12s %8s %8s %8s %8s %8s %8s %+8.3f %+8.3f %+8.3f\n",
                label, d[1], d[2], d[3], w[1], w[2], w[3],
                a[1], a[2], a[3]
        }'
}

print -r -- "$runs launches per case. Times are in milliseconds."
printf '%-12s %26s %26s %26s\n' '' 'Direct' 'Sandboxed' 'Paired added time'
printf '%-12s %8s %8s %8s %8s %8s %8s %8s %8s %8s\n' \
    'Program' median p90 max median p90 max median p90 max

failed=0
measure true "$empty_powers" /usr/bin/true || failed=1
measure sh-hook "$empty_powers" /bin/sh ./hook.sh || failed=1
measure sh-with-net "$net_powers" /bin/sh ./hook.sh || failed=1
if python=$(whence -p python3); then
    measure python3 "$empty_powers" "$python" -c 'import sys; sys.stdin.buffer.read()' || failed=1
else
    print -r -- 'Skipping python3 because it is unavailable.'
fi
if node_bin=$(whence -p node); then
    measure node "$empty_powers" "$node_bin" \
        -e 'require("node:fs").readFileSync(0)' || failed=1
else
    print -r -- 'Skipping node because it is unavailable.'
fi
exit $failed
