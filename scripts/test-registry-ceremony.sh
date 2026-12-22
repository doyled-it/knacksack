#!/bin/sh
set -eu

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
scratch=$1
REGISTRY_TOOLS_REAL=$2
FIXTURES=$scratch
WRANGLER_LOG=$scratch/wrangler.log
KS_REGISTRY_KEYS_DIR="$scratch/keys with spaces"
export REGISTRY_TOOLS_REAL FIXTURES WRANGLER_LOG KS_REGISTRY_KEYS_DIR
mkdir "$scratch/bin"

cat > "$scratch/bin/registry-tools" <<'STUB'
#!/bin/sh
set -eu
case $1 in
    check-key-dir)
        # Exercise the real guard except for the fixture path in target/.
        case $3 in
            "$FIXTURES/keys with spaces"|"$FIXTURES/keys with spaces/staging"|"$FIXTURES/keys with spaces/production") exit 0 ;;
        esac
        ;;
    gen-key)
        test "$2" = --kind
        test "$4" = --id
        test "$6" = --out
        umask 077
        cp "$FIXTURES/$5.seed" "$7/$5.seed"
        cp "$FIXTURES/$5.pub" "$7/$5.pub"
        exit 0
        ;;
esac
exec "$REGISTRY_TOOLS_REAL" "$@"
STUB

cat > "$scratch/bin/wrangler" <<'STUB'
#!/bin/sh
set -eu
{
    printf '%s\n' "$@"
    shasum -a 256 | cut -d ' ' -f 1
} > "$WRANGLER_LOG"
STUB

chmod +x "$scratch/bin/registry-tools" "$scratch/bin/wrangler"
PATH=$scratch/bin:$PATH
export PATH
cd "$scratch"
ceremony=$scripts/registry/ceremony.sh

# A declined ceremony cannot write key files or pass credentials to Wrangler.
if printf 'production\n' | sh "$ceremony" init staging --run-wrangler > refusal.out 2>&1; then
    echo 'Expected confirmation to fail' >&2
    exit 1
fi
grep -F 'type staging to continue' refusal.out
test ! -e "$KS_REGISTRY_KEYS_DIR"
test ! -e "$WRANGLER_LOG"

# This path is checked by the real binary, with a Git marker inside the fixture.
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
grep -F 'wrangler secret put ONLINE_KEY_SEED --env staging' init.out

printf 'production\n' | sh "$ceremony" init production > production.out 2>&1
diff -u wrangler.expected "$WRANGLER_LOG"
test -f "$KS_REGISTRY_KEYS_DIR/production/production-online-1.seed"

cp "$directory/staging-online-1.pub" original.pub
cp staging-online-2.pub "$directory/staging-online-1.pub"
if printf 'staging\n' | sh "$ceremony" rotate-online staging > changed.out 2>&1; then
    echo 'Expected a replaced public key file to be rejected' >&2
    exit 1
fi
test ! -e "$directory/staging-online-2.seed"
mv original.pub "$directory/staging-online-1.pub"

printf 'staging\n' | sh "$ceremony" rotate-online staging > rotate.out 2>&1
jq -e '.serial == 2 and [.keys[].key_id] == ["staging-online-1", "staging-online-2"]' "$directory/keys.json"
printf 'staging\n' | sh "$ceremony" resign-keys staging > resign.out 2>&1
jq -e '.serial == 3 and (.keys | length) == 2' "$directory/keys.json"
printf 'staging\n' | sh "$ceremony" revoke-online staging --key-id staging-online-2 > revoke.out 2>&1
jq -e '.serial == 4 and [.keys[].key_id] == ["staging-online-1", "staging-online-4"]' "$directory/keys.json"
sh "$ceremony" root-rotation > root-rotation.out 2>&1
test ! -e "$directory/staging-root-2.seed"
diff -u wrangler.expected "$WRANGLER_LOG"
for seed_file in ./*.seed; do
    if grep -qF -f "$seed_file" ./*.out "$WRANGLER_LOG"; then
        echo 'Seed text was disclosed' >&2
        exit 1
    fi
done
printf 'Verified confirmation, Git refusal, key list changes and Wrangler stdin\n'
