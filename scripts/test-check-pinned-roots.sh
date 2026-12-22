#!/bin/sh
set -eu

scratch_root=docs/superpowers/registry-live
mkdir -p "$scratch_root"
scratch=$(mktemp -d "$scratch_root/pins.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
fixture="$scratch/pinned.rs"
unset KS_FORBIDDEN_KEYS

# Base64 encodings of repeated bytes, for fixture use only.
key_a=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
key_b=AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=
url=https://registry.example.org/index
audience=knacksack-registry
entry_a="(\"root-a\", \"$key_a\"),"
entry_b="(\"root-b\", \"$key_b\"),"
roots="$entry_a $entry_b"
cases=0

write_constants() {
    printf '%s\n' \
        "pub const URL: &str = \"$1\";" \
        'pub const ROOT_KEYS: &[(&str, &str)] = &[' \
        "    $3" \
        '];' \
        "pub const OIDC_AUDIENCE: &str = \"$2\";" \
        'pub const OAUTH_CLIENT_ID: Option<&str> = None;'
}

write_fixture() {
    {
        printf '%s\n' '// BEGIN PINNED'
        write_constants "$@"
        printf '%s\n' '// END PINNED'
    } > "$fixture"
}

accept() {
    scripts/check-pinned-roots.sh --file "$fixture"
    cases=$((cases + 1))
}

reject() {
    if output=$(scripts/check-pinned-roots.sh --file "$fixture" 2>&1); then
        printf 'accepted an invalid fixture, expected %s\n' "$1" >&2
        exit 1
    fi
    for expected do
        if ! printf '%s\n' "$output" | grep -Fqx -- "$expected"; then
            printf 'missing diagnostic %s\n%s\n' "$expected" "$output" >&2
            exit 1
        fi
    done
    cases=$((cases + 1))
}

write_fixture "$url" "$audience" "$roots"
accept

write_fixture http://registry.example.org/index "$audience" "$roots"
reject 'URL must be a valid HTTPS registry URL'
write_fixture 'https://registry.example.org/index?query=1' "$audience" "$roots"
reject 'URL must be a valid HTTPS registry URL'
for host in registry.invalid example.org localhost 192.0.2.1 '[2001:db8::1]' 0x7f000001 'LOCALHOST.'; do
    write_fixture "https://$host/index" "$audience" "$roots"
    reject 'URL host must be a production hostname'
done

write_fixture "$url" "$audience" "$entry_a"
reject 'ROOT_KEYS must contain at least two entries'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"*invalid*\"),"
reject 'ROOT_KEYS entry 2 must encode exactly 32 bytes of base64'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"AA==\"),"
reject 'ROOT_KEYS entry 2 must encode exactly 32 bytes of base64'
write_fixture "$url" "$audience" "$entry_a (\"\", \"$key_b\"),"
reject 'ROOT_KEYS entry 2 has an invalid key id'
write_fixture "$url" "$audience" "$entry_a (\"root-a\", \"$key_b\"),"
reject 'ROOT_KEYS entry 2 has a duplicate key id'
write_fixture "$url" knacksack-registry-staging "$roots"
reject 'OIDC_AUDIENCE must be knacksack-registry'
write_fixture "$url" "$audience" "$roots"
export KS_FORBIDDEN_KEYS="root-a $key_b"
reject 'ROOT_KEYS entry 1 matches KS_FORBIDDEN_KEYS' 'ROOT_KEYS entry 2 matches KS_FORBIDDEN_KEYS'
unset KS_FORBIDDEN_KEYS

write_fixture 'https://example.org' knacksack-registry-staging ''
write_constants "$url" "$audience" "$roots" >> "$fixture"
reject 'URL host must be a production hostname' \
    'OIDC_AUDIENCE must be knacksack-registry' \
    'ROOT_KEYS must contain at least two entries'
write_constants "$url" "$audience" "$roots" > "$fixture"
reject 'expected one ordered BEGIN PINNED and END PINNED marker pair'
printf '%s\n' '// BEGIN PINNED' >> "$fixture"
reject 'expected one ordered BEGIN PINNED and END PINNED marker pair'
write_fixture "$url" "$audience" "$roots"
printf '%s\n' '// END PINNED' >> "$fixture"
reject 'expected one ordered BEGIN PINNED and END PINNED marker pair'

printf 'Verified %s pinned root fixtures\n' "$cases"
