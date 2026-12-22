#!/bin/sh
set +x
set -eu
# shellcheck disable=SC3045
ulimit -c 0 2>/dev/null || :

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

usage() {
    fail 'Usage: ceremony.sh init <staging|production> [--run-wrangler]
       ceremony.sh rotate-online <staging|production>
       ceremony.sh resign-keys <staging|production>
       ceremony.sh revoke-online <staging|production> [--key-id <id>]
       ceremony.sh root-rotation'
}

action=${1-}
[ -n "$action" ] || usage
shift
case "$action" in
    root-rotation) [ "$#" -eq 0 ] || usage ;;
    init|rotate-online|resign-keys|revoke-online)
        environment=${1-}
        case "$environment" in staging|production) ;; *) usage ;; esac
        shift
        ;;
    *) usage ;;
esac

run_wrangler=false
revoked=
case "$action:${1-}:$#" in
    init:--run-wrangler:1) run_wrangler=true ;;
    revoke-online:--key-id:2) revoked=$2; [ -n "$revoked" ] || usage ;;
    *::0) ;;
    *) usage ;;
esac

registry_tools=$(command -v "${KS_REGISTRY_TOOLS:-registry-tools}") || registry_tools=
jq_bin=$(command -v "${KS_JQ:-jq}") || jq_bin=
wrangler_bin=$(command -v "${KS_WRANGLER:-wrangler}") || wrangler_bin=
git_bin=$(command -v git) || git_bin=
printf 'registry-tools: %s\njq: %s\nwrangler: %s\ngit: %s\n' \
    "${registry_tools:-unavailable}" "${jq_bin:-unavailable}" "${wrangler_bin:-unavailable}" "${git_bin:-unavailable}"

[ -n "$registry_tools" ] || fail 'registry-tools was not found.'
[ -n "${KS_REGISTRY_KEYS_DIR:-}" ] || fail 'Set KS_REGISTRY_KEYS_DIR to a private directory outside Git.'
"$registry_tools" check-key-dir --out "$KS_REGISTRY_KEYS_DIR"
if [ "$action" = root-rotation ]; then
    printf '%s\n' \
        'Generate a new root offline for one environment and verify its backup.' \
        'Release a client that pins both roots and configure the service with both public keys.' \
        'After clients have upgraded, sign a higher-serial keys.json with the new root, verify it, and publish it.' \
        'After the transition, release clients and configure the service with only the new public root.' \
        'Retire the old seed under the offline backup rule. Keep production and staging custody separate.'
    exit 0
fi

[ -n "$jq_bin" ] || fail 'jq was not found.'
timestamp() {
    seconds=$((epoch + $1 * 86400))
    format=+%Y-%m-%dT%H:%M:%SZ
    date -u -d "@$seconds" "$format" 2>/dev/null || date -u -r "$seconds" "$format"
}
public_key() {
    value=$(cat "$1") || fail 'Could not read a public key file.'
    case "$value" in
        ed25519-public:*) printf '%s\n' "${value#ed25519-public:}" ;;
        *) fail 'this is either a seed or a public key file from an older version of the tool without the ed25519-public: marker; public keys must start with ed25519-public:' ;;
    esac
}
upload_command() {
    printf '"$%s" secret put ONLINE_KEY_SEED --env %s < "$%s/%s/%s.seed"\n' \
        '{KS_WRANGLER:-wrangler}' "$environment" KS_REGISTRY_KEYS_DIR "$environment" "$online"
}

directory=$KS_REGISTRY_KEYS_DIR/$environment
case "$directory" in /*) ;; *) directory=$(pwd -P)/$directory ;; esac
"$registry_tools" check-key-dir --out "$directory"
keys=$directory/keys.json
root=$environment-root
serial_number() {
    "$jq_bin" -er '.serial | select(type == "number" and . >= 1 and . <= 9007199254740991 and floor == .)' "$keys"
}

case "$action" in
    init)
        [ ! -e "$keys" ] || fail 'This environment already has keys.json.'
        serial=1
        printf 'Generate a root, an online key and three operator keys for %s. Sign the initial keys.json.\n' "$environment"
        if "$run_wrangler"; then
            printf 'After signing, upload the online seed to Wrangler for %s.\n' "$environment"
            [ -n "$wrangler_bin" ] || fail 'Wrangler is required with --run-wrangler.'
        fi
        ;;
    *)
        [ -f "$keys" ] || fail 'This environment needs an existing keys.json.'
        previous_serial=$(serial_number) || fail 'The current keys.json has an invalid serial.'
        [ "$previous_serial" -lt 9007199254740991 ] || fail 'The current keys.json is already at the maximum serial.'
        serial=$((previous_serial + 1))
        root=$("$jq_bin" -er '.signature.key_id' "$keys")
        case "$root" in
            ''|*[!A-Za-z0-9_-]*) fail 'The current keys.json contains an invalid root key id.' ;;
        esac
        pin=$(public_key "$directory/$root.pub")
        status=0
        "$registry_tools" verify-keys --root "$root:$pin" --file "$keys" --allow-expired || status=$?
        [ "$status" -eq 0 ] || [ "$status" -eq 3 ] || fail 'The current keys.json did not verify.'
        epoch=$(date -u +%s)
        # shellcheck disable=SC2016
        "$jq_bin" -r --arg now "$(timestamp 0)" --arg cutoff "$(timestamp 30)" \
            '.keys[] | select(.not_before <= $now and .not_after > $now and .not_after < $cutoff)
            | "warning: online key \(.key_id) expires at \(.not_after). The 90-day rotation is due."' "$keys"
        case "$action" in
            rotate-online)
                printf 'Generate a new online key for %s and sign keys.json with both the old and new online keys.\n' "$environment"
                ;;
            resign-keys)
                printf 'Sign a fresh keys.json for %s using the remaining unexpired online keys.\n' "$environment"
                ;;
            revoke-online)
                if [ -z "$revoked" ]; then
                    # shellcheck disable=SC2016
                    revoked=$("$jq_bin" -er \
                        '[.keys[] | select(.key_id | startswith($prefix) and (split("-")[-1] | test("^[0-9]+$")))]
                        | max_by(.key_id | split("-")[-1] | tonumber).key_id // empty' \
                        --arg prefix "$environment-online-" "$keys") ||
                        fail 'No online key to revoke. Pass --key-id.'
                fi
                # shellcheck disable=SC2016
                "$jq_bin" -e --arg key "$revoked" 'any(.keys[]; .key_id == $key)' "$keys" >/dev/null ||
                    fail 'The selected online key is absent from keys.json.'
                printf 'Remove %s from the %s key list and generate a replacement online key.\n' "$revoked" "$environment"
                ;;
        esac
        ;;
esac

printf 'To confirm, type %s to continue: ' "$environment" >&2
IFS= read -r confirmation || fail 'Confirmation required.'
[ "$confirmation" = "$environment" ] || fail 'Confirmation did not match the environment.'

umask 077
mkdir -p "$directory"
"$registry_tools" check-key-dir --out "$directory"
lock=$directory/.ceremony.lock
mkdir "$lock" || fail 'A ceremony is already in progress or left a lock after interruption.'
stage=
cleanup() {
    if [ -n "$stage" ]; then
        rm -f "$stage/keys.json" "$stage/online.tsv"
        rmdir "$stage"
    fi
    rmdir "$lock"
}
trap cleanup 0
trap 'exit 1' HUP INT TERM
stage=$(mktemp -d "$directory/.ceremony.XXXXXXXXXX")

if [ "$action" = init ]; then
    [ ! -e "$keys" ] || fail 'The environment changed while awaiting confirmation.'
else
    [ "$(serial_number)" = "$previous_serial" ] || fail 'The key list changed while awaiting confirmation.'
fi

epoch=$(date -u +%s)
now=$(timestamp 0)
expires=$(timestamp 180)
online_end=$(timestamp 120)
online=$environment-online-$serial

set --
if [ "$action" != init ]; then
    # shellcheck disable=SC2016
    "$jq_bin" -r --arg now "$now" --arg revoked "$revoked" \
        '.keys[] | select(.key_id != $revoked and .not_after >= $now)
        | [.key_id, .not_before, .not_after, .public] | @tsv' "$keys" > "$stage/online.tsv"
    tab=$(printf '\t')
    while IFS="$tab" read -r id not_before not_after public; do
        case "$id" in
            ''|*[!A-Za-z0-9_-]*) fail 'The current keys.json contains an invalid online key id.' ;;
        esac
        stored_public=$(public_key "$directory/$id.pub")
        [ "$stored_public" = "$public" ] ||
            fail "The public key file for $id differs from the signed key list."
        set -- "$@" --online "$id:$directory/$id.pub:$not_before:$not_after"
    done < "$stage/online.tsv"
fi

prepare_key() {
    id=$1
    if [ -f "$directory/$id.seed" ] && [ -f "$directory/$id.pub" ]; then
        "$registry_tools" check-key-pair --seed "$directory/$id.seed" --public "$directory/$id.pub"
    else
        "$registry_tools" gen-key --id "$id" --out "$directory"
    fi
}

if [ "$action" = init ]; then
    prepare_key "$root"
    for custodian in primary backup custodian; do
        prepare_key "$environment-operator-$custodian"
    done
fi
if [ "$action" != resign-keys ]; then
    prepare_key "$online"
    set -- "$@" --online "$online:$directory/$online.pub:$now:$online_end"
fi
[ "$#" -gt 0 ] || fail 'No unexpired online keys remain. Run rotate-online to generate one.'

if [ "$action" = init ]; then
    set -- --initial "$@"
else
    set -- --current "$keys" "$@"
fi
"$registry_tools" sign-keys --root-seed "$directory/$root.seed" --root-id "$root" \
    --serial "$serial" --expires-at "$expires" "$@" --out "$stage/keys.json"
pin=$(public_key "$directory/$root.pub")
"$registry_tools" verify-keys --root "$root:$pin" --file "$stage/keys.json"
mv -f "$stage/keys.json" "$keys"
printf 'Verified local keys.json serial %s for %s. Publish it as v1/keys.json.\n' "$serial" "$environment"

if [ "$action" = init ]; then
    "$registry_tools" config-fragment --env "$environment" --deployment-id "$environment" \
        --root "$root:$directory/$root.pub" \
        --operator "$environment-operator-primary:$directory/$environment-operator-primary.pub" \
        --operator "$environment-operator-backup:$directory/$environment-operator-backup.pub" \
        --operator "$environment-operator-custodian:$directory/$environment-operator-custodian.pub"
fi

if [ "$action" != resign-keys ]; then
    upload_command
    if "$run_wrangler"; then
        if ! "$wrangler_bin" secret put ONLINE_KEY_SEED --env "$environment" < "$directory/$online.seed"; then
            printf '%s\n' 'Retry the upload manually. This environment already has keys.json.' >&2
            upload_command >&2
            exit 1
        fi
    else
        printf 'Follow the deployment order before switching the online secret.\n'
    fi
fi
