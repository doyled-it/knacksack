#!/bin/sh
# Run the Linux cases in a disposable arm64 Docker container.
set -eu
proof=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$proof/.." && pwd)
image=rust:1.100.1-bookworm
container=${SANDBOX_LINUX_CONTAINER:-}
owned=0
status=0
# shellcheck disable=SC2329
cleanup() {
  if [ "$owned" -eq 1 ]; then docker rm -f "$container" >/dev/null; fi
}
trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

printf '\n## Linux container setup\n\n```text\n'
if [ -z "$container" ]; then
  printf '$ docker run --platform linux/arm64 -d %s sleep 3600\n' "$image"
  container=$(docker run --platform linux/arm64 -d -e RUSTUP_TOOLCHAIN=1.100.1 \
    -e CARGO_TARGET_DIR=/target "$image" sleep 3600)
  owned=1
  printf '$ git ls-files -z | tar -cf - --null -T - | docker exec -i <container> sh -ec %s\n' \
    "'mkdir /src; tar -xf - -C /src; cd /src; cargo build --release --locked'"
  (cd "$repo" && git ls-files -z | COPYFILE_DISABLE=1 tar -cf - --no-xattrs --null -T -) |
    docker exec -i "$container" sh -ec 'mkdir /src; tar -xf - -C /src; cd /src; cargo build --release --locked' ||
    { echo 'NOT DONE: Linux release binary could not be built.'; printf '```\n'; exit 1; }
  echo '$ apt-get update && apt-get install -y --no-install-recommends nodejs npm python3'
  docker exec "$container" sh -ec 'apt-get update -qq && apt-get install -y -qq --no-install-recommends nodejs npm python3 >/tmp/proof-apt.log 2>&1 || { tail -20 /tmp/proof-apt.log; exit 1; }' ||
    status=1
else
  echo 'Using the release binary in the prepared Linux container.'
fi
printf '$ tar -cf - proof | docker exec -i <container> tar -xf - -C /proof-run\n'
docker exec "$container" mkdir -p /proof-run
COPYFILE_DISABLE=1 tar -C "$repo" -cf - --no-xattrs --exclude=__pycache__ proof |
  docker exec -i "$container" tar -xf - -C /proof-run
npm_status=0
if [ "$owned" -eq 0 ] && docker exec "$container" test -x /opt/proof-agents/bin/claude &&
   docker exec "$container" test -x /opt/proof-agents/bin/codex; then
  echo '$ env -i HOME=<scratch> PATH=/usr/bin:/bin npm list -g --prefix /opt/proof-agents --depth=0'
  set -- list -g --prefix /opt/proof-agents --depth=0
else
  echo '$ env -i HOME=<scratch> PATH=/usr/bin:/bin timeout 1500 npm install -g --prefix /opt/proof-agents @anthropic-ai/claude-code @openai/codex'
  set -- install -g --prefix /opt/proof-agents @anthropic-ai/claude-code @openai/codex
fi
docker exec "$container" sh -ec '
  scratch=$(mktemp -d)
  trap '\''rm -rf "$scratch"'\'' EXIT
  echo "HOME=<scratch>"
  env -i HOME="$scratch" PATH=/usr/bin:/bin timeout 1500 npm "$@"
' fixture "$@" || npm_status=$?
printf '[exit %s]\n' "$npm_status"
if [ "$npm_status" -ne 0 ]; then
  echo 'NOT DONE: Linux real-agent install failed.'
  status=1
fi
docker exec "$container" install -d -o 1000 -g 1000 /tmp/proof-uid1000
printf '```\n'

linux_run() {
  uid=$1 mode=$2 user_home=$3 latency=$4 direct=$5
  result=0
  docker exec -u "$uid:$uid" -e "HOME=$user_home" \
    -e SANDBOX_PROOF_SECTION=child -e "SANDBOX_PROOF_MODE=$mode" \
    -e "SANDBOX_PROOF_LATENCY=$latency" -e "SANDBOX_PROOF_DIRECT=$direct" "$container" sh -ec \
    'PATH=/opt/proof-agents/bin:$PATH; export PATH; cd /proof-run; proof/sandbox.sh /target/release/ks' ||
    result=$?
  if [ "$result" -eq 90 ]; then exit 90; fi
  if [ "$result" -ne 0 ]; then status=1; fi
}

linux_run 0 fake /root 0 1
linux_run 1000 fake /tmp/proof-uid1000 1 1
if [ "$npm_status" -eq 0 ]; then
  linux_run 1000 real /tmp/proof-uid1000 0 0
fi
exit "$status"
