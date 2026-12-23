#!/bin/sh
set -eu

status=0
output=$(KS_REQUIRE_RELEASE_PINS=1 cargo +stable test -p knacksack --lib --locked \
    registry_client::compiled_registry_pins_match_client_configuration -- --exact --color never) ||
    status=$?
printf '%s\n' "$output"
[ "$status" -eq 0 ] || exit "$status"

if ! printf '%s\n' "$output" | grep -q '^test result: ok\. 1 passed; 0 failed; 0 ignored;'; then
    printf '%s\n' 'error: expected exactly one passing compiled registry pin test' >&2
    exit 1
fi
