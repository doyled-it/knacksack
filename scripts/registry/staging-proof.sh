#!/bin/sh
set -eu

# shellcheck source=scripts/registry/common.sh
. "$(dirname -- "$0")/common.sh"
# shellcheck source=scripts/registry/environments.env
. "$registry_dir/environments.env"

[ "${KS_REGISTRY_HOST-$STAGING_HOST}" = "$STAGING_HOST" ] ||
    fail 'KS_REGISTRY_HOST must match the tracked staging host.'
exec python3 -I "$registry_dir/staging_proof.py" "$STAGING_HOST" "$@"
