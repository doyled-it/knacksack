#!/bin/sh
set -eu

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/home" "$scratch/bin" "$scratch/no-hash"
archive_root=$scratch/releases
test_path=$scratch/bin
for tool in awk cp curl gzip mkdir mktemp mv rm sed tar chmod; do
    ln -s "$(command -v "$tool")" "$test_path/$tool"
    ln -s "$(command -v "$tool")" "$scratch/no-hash/$tool"
done
if command -v sha256sum >/dev/null 2>&1; then
    ln -s "$(command -v sha256sum)" "$test_path/sha256sum"
    hash() { sha256sum "$1"; }
else
    ln -s "$(command -v shasum)" "$test_path/shasum"
    hash() { shasum -a 256 "$1"; }
fi

fake_uname() {
    for path in "$test_path" "$scratch/no-hash"; do
        printf '#!/bin/sh\ncase "%s" in\n-s) echo "%s" ;;\n-m) echo "%s" ;;\nesac\n' "\$1" \
            "$1" "$2" > "$path/uname"
        chmod +x "$path/uname"
    done
}

make_release() {
    release=$archive_root/download/v$1
    name=knacksack-$1-$2
    mkdir -p "$release" "$scratch/$name"
    for binary in ks knacksack; do
        printf '#!/bin/sh\nprintf "knacksack %s\\n"\n' "$1" > "$scratch/$name/$binary"
    done
    touch "$scratch/$name/LICENSE" "$scratch/$name/README.md"
    tar -czf "$release/$name.tar.gz" -C "$scratch" "$name"
    (cd "$release" && hash "$name.tar.gz" >> SHA256SUMS)
}

run_install() {
    dest=$1
    shift
    env -i HOME="$scratch/home" TMPDIR="$scratch" PATH="$test_path" NO_COLOR=1 \
        KS_RELEASE_BASE_URL="file://$archive_root" KS_VERSION=1.2.3 \
        KS_INSTALL_DIR="$dest" "$@" /bin/sh "$script_dir/install.sh" \
        > "$scratch/stdout" 2> "$scratch/stderr"
}

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    cat "$scratch/stdout" "$scratch/stderr" >&2
    exit 1
}

make_release 1.2.3 x86_64-unknown-linux-musl
make_release 2.0.0 aarch64-apple-darwin
fake_uname Linux x86_64
run_install "$scratch/install space" || fail 'success'
for binary in ks knacksack; do
    [ "$("$dest/$binary")" = 'knacksack 1.2.3' ] || fail "installed $binary"
done
grep -q '^Installed knacksack 1.2.3' "$scratch/stderr" || fail 'success status'
test ! -s "$scratch/stdout" || fail 'stdout is empty'
printf 'PASS: success\n'

grep -Fq 'export PATH=' "$scratch/stderr" || fail 'PATH hint'
run_install "$dest" PATH="$test_path:$dest" || fail 'install on PATH'
if grep -Fq 'export PATH=' "$scratch/stderr"; then fail 'already on PATH'; fi
printf 'PASS: PATH hint\n'

fake_uname Darwin arm64
run_install "$scratch/pinned" KS_VERSION=v2.0.0 || fail 'version pin'
[ "$("$dest/ks")" = 'knacksack 2.0.0' ] || fail 'pinned version'
printf 'PASS: KS_VERSION pin\n'

stale="$scratch/stale install/.knacksack-install"
mkdir -p "$stale"
if run_install "$scratch/stale install" KS_VERSION=2.0.0; then fail 'stale stage accepted'; fi
grep -Fq "help: after any other installer finishes, run rm -rf -- '$stale'" "$scratch/stderr" ||
    fail 'stale stage removal command'
test -d "$stale" || fail 'stale stage was removed'
printf 'PASS: stale stage diagnostic names the removal command\n'

mv "$test_path/curl" "$test_path/real-curl"
printf '%s\n' '#!/bin/sh' 'printf "unexpected curl request\n" >&2' 'exit 99' > "$test_path/curl"
chmod +x "$test_path/curl"
for base in 'https://example.invalid/releases' 'http://localhost.example.invalid/releases' \
    'http://localhost:80@example.invalid/releases' 'https://127.0.0.1:bad/releases'; do
    if run_install "$scratch/remote" KS_RELEASE_BASE_URL="$base"; then fail 'remote base accepted'; fi
    grep -q '^error: unsupported release URL' "$scratch/stderr" || fail "invalid fixture base: $base"
done
mv "$test_path/real-curl" "$test_path/curl"
printf 'PASS: invalid release base URLs are rejected\n'

mv "$test_path/curl" "$test_path/real-curl"
printf '%s\n' '#!/bin/sh' 'printf "BusyBox wget\n"' > "$test_path/wget"
chmod +x "$test_path/wget"
if run_install "$scratch/busybox" KS_RELEASE_BASE_URL=http://127.0.0.1; then fail 'BusyBox wget accepted'; fi
grep -Fq 'GNU Wget' "$scratch/stderr" || fail 'GNU Wget diagnostic'
grep -q 'help:.*install.*curl' "$scratch/stderr" || fail 'GNU Wget fallback help'
mv "$test_path/real-curl" "$test_path/curl"
printf 'PASS: BusyBox wget is rejected with help to install curl\n'

fake_uname Linux x86_64
printf 'tamper' >> "$archive_root/download/v1.2.3/knacksack-1.2.3-x86_64-unknown-linux-musl.tar.gz"
if run_install "$scratch/mismatch"; then fail 'checksum mismatch succeeded'; fi
grep -q '^error:.*checksum' "$scratch/stderr" || fail 'checksum diagnostic'
[ ! -e "$dest/ks" ] && [ ! -e "$dest/knacksack" ] || fail 'partial install'
printf 'PASS: checksum mismatch aborts without installing either binary\n'

fake_uname Linux riscv64
if run_install "$scratch/unknown"; then fail 'unsupported architecture succeeded'; fi
grep -q '^error:.*architecture' "$scratch/stderr" || fail 'architecture diagnostic'
printf 'PASS: unknown architecture\n'

fake_uname Linux x86_64
if run_install "$scratch/no-tool" PATH="$scratch/no-hash"; then fail 'missing hash tool succeeded'; fi
grep -q '^error:.*SHA-256 tool' "$scratch/stderr" || fail 'missing tool diagnostic'
[ ! -e "$dest" ] || fail 'missing hash tool changed the destination'
printf 'PASS: missing hash tool\n'

fake_uname Darwin arm64
blocked=$scratch/blocked
mkdir -p "$blocked/knacksack"
printf 'previous install' > "$blocked/ks"
if run_install "$blocked" KS_VERSION=2.0.0; then fail 'blocked replacement succeeded'; fi
[ "$(cat "$blocked/ks")" = 'previous install' ] || fail 'previous install changed'
test -d "$blocked/knacksack" || fail 'existing directory removed'
printf 'PASS: blocked replacement preserves existing files\n'

rollback=$scratch/rollback
mkdir "$rollback"
printf 'previous ks' > "$rollback/ks"
printf 'previous knacksack' > "$rollback/knacksack"
mv "$test_path/mv" "$test_path/real-mv"
printf '%s\n' '#!/bin/sh' "case \"\$2\" in */.knacksack-install/knacksack) exit 1 ;; esac" \
    "exec real-mv \"\$@\"" > "$test_path/mv"
chmod +x "$test_path/mv"
if run_install "$rollback" KS_VERSION=2.0.0; then fail 'failed move succeeded'; fi
[ "$(cat "$rollback/ks")" = 'previous ks' ] || fail 'ks was not restored'
[ "$(cat "$rollback/knacksack")" = 'previous knacksack' ] || fail 'knacksack was not restored'
test ! -e "$rollback/.knacksack-install" || fail 'staging directory was not removed'
printf 'PASS: failed second move rolls back both binaries\n'
