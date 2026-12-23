#!/bin/sh
set -eu

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
scratch=$1
KS_REGISTRY_TOOLS=$2
KS_JQ=$(command -v jq)
WRANGLER_LOG=$scratch/wrangler.log
KS_REGISTRY_KEYS_DIR="$scratch/keys with spaces"
KS_WRANGLER="$scratch/wrangler stub"
export KS_REGISTRY_TOOLS KS_JQ KS_WRANGLER WRANGLER_LOG KS_REGISTRY_KEYS_DIR

cat > "$KS_WRANGLER" <<'STUB'
#!/bin/sh
set -eu
{
    printf '%s\n' "$@"
    shasum -a 256 | cut -d ' ' -f 1
} > "$WRANGLER_LOG"
[ "${WRANGLER_FAIL:-0}" -eq 0 ]
STUB
chmod +x "$KS_WRANGLER"
cd "$scratch"
ceremony=$scripts/registry/ceremony.sh

# The real guard permits an outside directory, but refusal still writes nothing.
if printf 'production\n' | sh "$ceremony" init staging --run-wrangler > refusal.out 2>&1; then
    echo 'Expected confirmation to fail' >&2
    exit 1
fi
grep -F "registry-tools: $KS_REGISTRY_TOOLS" refusal.out
grep -F "jq: $KS_JQ" refusal.out
grep -F "wrangler: $KS_WRANGLER" refusal.out
grep -F "git: $(command -v git)" refusal.out
grep -F 'type staging to continue' refusal.out
test ! -e "$KS_REGISTRY_KEYS_DIR"
test ! -e "$WRANGLER_LOG"

mkdir -p "$scratch/repo/.git"
if printf 'staging\n' | KS_REGISTRY_KEYS_DIR="$scratch/repo/private" sh "$ceremony" init staging > git.out 2>&1; then
    echo 'Expected the Git work tree to be rejected' >&2
    exit 1
fi
grep -F 'Git work tree' git.out
test ! -e "$scratch/repo/private"

printf 'staging\n' | sh "$ceremony" init staging --run-wrangler > init.out 2>&1
directory="$KS_REGISTRY_KEYS_DIR/staging"
expected_hash=$(shasum -a 256 < "$directory/staging-online-1.seed" | cut -d ' ' -f 1)
printf '%s\n' secret put ONLINE_KEY_SEED --env staging "$expected_hash" > wrangler.expected
diff -u wrangler.expected "$WRANGLER_LOG"
grep -F 'secret put ONLINE_KEY_SEED --env staging <' init.out

cp "$directory/staging-root.pub" tagged.pub
sed 's/^ed25519-public://' tagged.pub > "$directory/staging-root.pub"
if printf 'staging\n' | sh "$ceremony" rotate-online staging > legacy-public.out 2>&1; then
    echo 'Expected the legacy public file to require a marker' >&2
    exit 1
fi
grep -F 'this is either a seed or a public key file from an older version of the tool without the ed25519-public: marker; public keys must start with ed25519-public:' legacy-public.out
mv tagged.pub "$directory/staging-root.pub"

printf 'production\n' | sh "$ceremony" init production > production.out 2>&1
diff -u wrangler.expected "$WRANGLER_LOG"
test -f "$KS_REGISTRY_KEYS_DIR/production/production-online-1.seed"

cp "$directory/staging-online-1.pub" original.pub
cp "$directory/staging-root.pub" "$directory/staging-online-1.pub"
if printf 'staging\n' | sh "$ceremony" rotate-online staging > changed.out 2>&1; then
    echo 'Expected a replaced public key file to be rejected' >&2
    exit 1
fi
test ! -e "$directory/staging-online-2.seed"
mv original.pub "$directory/staging-online-1.pub"

printf 'staging\n' | sh "$ceremony" rotate-online staging > rotate.out 2>&1
"$KS_JQ" -e '.serial == 2 and [.keys[].key_id] == ["staging-online-1", "staging-online-2"]' "$directory/keys.json"
printf 'staging\n' | sh "$ceremony" resign-keys staging > resign.out 2>&1
"$KS_JQ" -e '.serial == 3 and (.keys | length) == 2' "$directory/keys.json"
printf 'staging\n' | sh "$ceremony" revoke-online staging --key-id staging-online-2 > revoke.out 2>&1
"$KS_JQ" -e '.serial == 4 and [.keys[].key_id] == ["staging-online-1", "staging-online-4"]' "$directory/keys.json"
sh "$ceremony" root-rotation > root-rotation.out 2>&1
test ! -e "$directory/staging-root-2.seed"
diff -u wrangler.expected "$WRANGLER_LOG"

if printf 'production\n' | WRANGLER_FAIL=1 KS_REGISTRY_KEYS_DIR="$scratch/upload-failure" \
    sh "$ceremony" init production --run-wrangler > upload-failure.out 2>&1; then
    echo 'Expected the failed upload to fail the ceremony' >&2
    exit 1
fi
grep -F 'Retry the upload manually' upload-failure.out
grep -F 'secret put ONLINE_KEY_SEED --env production <' upload-failure.out
test -f "$scratch/upload-failure/production/keys.json"
if printf 'production\n' | KS_REGISTRY_KEYS_DIR="$scratch/upload-failure" \
    sh "$ceremony" init production --run-wrangler > upload-retry.out 2>&1; then
    echo 'Expected init to refuse an installed key list' >&2
    exit 1
fi

epoch=$(date -u +%s)
timestamp() {
    seconds=$((epoch + $1 * 86400))
    date -u -d "@$seconds" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null ||
        date -u -r "$seconds" +%Y-%m-%dT%H:%M:%SZ
}
fixture_list() {
    base=$scratch/$1
    id=$2
    start=$3
    online_end=$4
    list_end=$5
    dir=$base/staging
    "$KS_REGISTRY_TOOLS" gen-key --id staging-root --out "$dir"
    "$KS_REGISTRY_TOOLS" gen-key --id "$id" --out "$dir"
    KS_REGISTRY_TOOLS_TEST_CLOCK=1 "$KS_REGISTRY_TOOLS" sign-keys --initial \
        --root-seed "$dir/staging-root.seed" --root-id staging-root --serial 1 \
        --now "$(timestamp "$start")" --expires-at "$(timestamp "$list_end")" \
        --online "$id:$dir/$id.pub:$(timestamp "$start"):$(timestamp "$online_end")" \
        --out "$dir/keys.json"
}
fixture_list reminder old-key -101 19 79 > reminder-setup.out
printf 'staging\n' | KS_REGISTRY_KEYS_DIR="$scratch/reminder" sh "$ceremony" resign-keys staging > reminder.out 2>&1
grep -F '90-day rotation is due' reminder.out
if KS_REGISTRY_KEYS_DIR="$scratch/reminder" sh "$ceremony" revoke-online staging < /dev/null > no-default.out 2>&1; then
    echo 'Expected missing default revocation candidate to fail' >&2
    exit 1
fi
grep -F 'No online key to revoke' no-default.out

fixture_list expired staging-online-1 -181 -61 -1 > expired-setup.out
if printf 'staging\n' | KS_REGISTRY_KEYS_DIR="$scratch/expired" sh "$ceremony" resign-keys staging > expired-resign.out 2>&1; then
    echo 'Expected an expired list with no active online keys to require rotation' >&2
    exit 1
fi
grep -F 'No unexpired online keys remain' expired-resign.out
printf 'staging\n' | KS_REGISTRY_KEYS_DIR="$scratch/expired" sh "$ceremony" rotate-online staging > expired-rotate.out 2>&1
grep -F 'keys.json expired at' expired-rotate.out
"$KS_JQ" -e '.serial == 2 and [.keys[].key_id] == ["staging-online-2"]' "$scratch/expired/staging/keys.json"

fixture_list expired-revoke staging-online-1 -181 -61 -1 > expired-revoke-setup.out
printf 'staging\n' | KS_REGISTRY_KEYS_DIR="$scratch/expired-revoke" sh "$ceremony" revoke-online staging --key-id staging-online-1 > expired-revoke.out 2>&1
grep -F 'keys.json expired at' expired-revoke.out
"$KS_JQ" -e '.serial == 2 and [.keys[].key_id] == ["staging-online-2"]' "$scratch/expired-revoke/staging/keys.json"

for seed_file in ./*/*/*.seed; do
    if grep -qF -f "$seed_file" ./*.out "$WRANGLER_LOG"; then
        echo 'Seed text was disclosed' >&2
        exit 1
    fi
done
printf 'Verified confirmation, Git refusal, rotation, recovery and Wrangler stdin\n'
