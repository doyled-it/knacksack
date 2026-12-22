#!/bin/sh
set -eu

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
fixture="$scratch/pinned.rs"
unset KS_FORBIDDEN_KEYS

# Public keys from the RFC 8032 test vectors.
key_a=11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=
key_b=PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw=
url=https://registry.example.org.production/index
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
        "pub const OAUTH_CLIENT_ID: Option<&str> = ${4:-Some(\"fixture-client\")};"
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

write_fixture "$url" "$audience" "$roots" None
reject 'OAUTH_CLIENT_ID must be Some with a non-empty production client ID'
write_fixture "$url" "$audience" "$roots" 'Some("")'
reject 'OAUTH_CLIENT_ID must be Some with a non-empty production client ID'

write_fixture http://registry.example.org/index "$audience" "$roots"
reject 'URL must be a valid HTTPS registry URL'
write_fixture 'https://registry.example.org/index?query=1' "$audience" "$roots"
reject 'URL must be a valid HTTPS registry URL'
for invalid_url in \
    'https://user@registry.example.org.production/index' \
    'https://registry.example.org.production:0/index' \
    "https://registry.example.org.production/$(printf '\303\251')" \
    'https://registry%2eexample.org.production/index'; do
    write_fixture "$invalid_url" "$audience" "$roots"
    reject 'URL must be a valid HTTPS registry URL'
done
for host in registry.invalid foo.registry.invalid example.org index.example.org \
    example.com example.net registry.test intranet localhost 192.0.2.1 \
    '[2001:db8::1]' 0x7f000001 'LOCALHOST.'; do
    write_fixture "https://$host/index" "$audience" "$roots"
    reject 'URL host must be a production hostname'
done

write_fixture "$url" "$audience" "$entry_a"
reject 'ROOT_KEYS must contain at least two entries'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"*invalid*\"),"
reject 'ROOT_KEYS entry 2 must encode exactly 32 bytes of base64'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"AA==\"),"
reject 'ROOT_KEYS entry 2 must encode exactly 32 bytes of base64'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"${key_b%w=}x=\"),"
reject 'ROOT_KEYS entry 2 must encode exactly 32 bytes of base64'
write_fixture "$url" "$audience" "$entry_a (\"\", \"$key_b\"),"
reject 'ROOT_KEYS entry 2 has an invalid key id'
write_fixture "$url" "$audience" "$entry_a (\"root-a\", \"$key_b\"),"
reject 'ROOT_KEYS entry 2 has a duplicate key id'
write_fixture "$url" "$audience" "$entry_a (\"root-b\", \"$key_a\"),"
reject 'ROOT_KEYS entry 2 has a duplicate public key'
write_fixture "$url" knacksack-registry-staging "$roots"
reject 'OIDC_AUDIENCE must be knacksack-registry'
write_fixture "$url" "$audience" "$roots"
export KS_FORBIDDEN_KEYS="root-a $key_b"
reject 'ROOT_KEYS entry 1 matches KS_FORBIDDEN_KEYS' 'ROOT_KEYS entry 2 matches KS_FORBIDDEN_KEYS'
export KS_FORBIDDEN_KEYS="root-a,$key_b"
reject 'KS_FORBIDDEN_KEYS entries must be space-separated'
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
{
    printf '%s\n' '// END PINNED'
    write_constants "$url" "$audience" "$roots"
    printf '%s\n' '// BEGIN PINNED'
} > "$fixture"
reject 'expected one ordered BEGIN PINNED and END PINNED marker pair'
{
    printf '%s\n' '// BEGIN PINNED' '  // A comment inside the pin block'
    write_constants "$url" "$audience" "$roots"
    printf '%s\n' '// END PINNED'
} > "$fixture"
accept

printf 'Verified %s pinned root fixtures\n' "$cases"

cat > "$scratch/cargo" <<'MOCK'
#!/bin/sh
test "$KS_REQUIRE_RELEASE_PINS" = 1 || exit 2
printf '%s\n' "$CARGO_TEST_SUMMARY"
exit "${CARGO_TEST_STATUS:-0}"
MOCK
chmod +x "$scratch/cargo"

one_test='test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s'
zero_tests='test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s'

PATH="$scratch:$PATH" CARGO_TEST_SUMMARY="$one_test" sh scripts/check-compiled-registry-pins.sh > /dev/null
if output=$(PATH="$scratch:$PATH" CARGO_TEST_SUMMARY="$zero_tests" sh scripts/check-compiled-registry-pins.sh 2>&1); then
    printf 'accepted a release with no compiled-pin test result\n' >&2
    exit 1
fi
printf '%s\n' "$output" | grep -Fqx 'error: expected exactly one passing compiled registry pin test'
if PATH="$scratch:$PATH" CARGO_TEST_SUMMARY="$one_test" CARGO_TEST_STATUS=101 sh scripts/check-compiled-registry-pins.sh > /dev/null; then
    printf 'accepted a failed compiled-pin test command\n' >&2
    exit 1
fi
printf 'Verified 3 compiled-pin test runner fixtures\n'
