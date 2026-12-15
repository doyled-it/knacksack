#!/bin/sh
# Gate S transcript for #25 (the docs site): everything except the screen inspection.
#
# Usage: proof/docs-site.sh [path-to-ks] | CLEAN_REPO=$PWD proof/sync-commands-clean.sh > docs/proof/docs-site.md
#
# Section 6 edits docs/commands.md in place for two deliberate breakages and restores it
# from a copy on exit, interrupt or termination. Run it on a clean working tree.
#
# The tutorial runs from one `env -i HOME=<scratch>` environment, exactly as the page
# tells a reader to, so the output on the page is the output recorded here. The real
# home is audited after the run. The screen inspection (phone, tablet and desktop,
# light and dark) is recorded by hand under "Screen inspection" afterwards.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
KS=${1:-$REPO/target/debug/ks}
case "$KS" in /*) ;; *) KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS") ;; esac
[ -x "$KS" ] || { echo "$KS is not an executable" >&2; exit 1; }
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
export SCRATCH
scratch_init
for agent_cli in claude codex; do
  command -v "$agent_cli" >/dev/null 2>&1 || { echo "$agent_cli is not installed; the tutorial needs both agents" >&2; exit 1; }
done
AGENT_PATH=/usr/bin:/bin:$(dirname "$(command -v claude)"):$(dirname "$(command -v codex)")
PROJ=$SCRATCH/demo
mkdir -p "$PROJ"

kenv() {
  echo "env -i HOME=$SCRATCH PATH=$AGENT_PATH KNACKSACK_CACHE_DIR=$SCRATCH/cache KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state NO_COLOR=1"
}
# run <args...>: ks in the current directory under the scratch HOME, with its exit status.
run() {
  printf '$ ks %s\n' "$*"
  # shellcheck disable=SC2046
  $(kenv) "$KS" "$@" 2>&1 </dev/null
  echo "[exit $?]"
}
block() { printf '\n```text\n'; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }
para() { printf '\n%s\n' "$1"; }
# The project path is shown as ~/demo, as on the tutorial page.
tilde() { sed "s#$PROJ#~/demo#g"; }

echo "# Docs site transcript"
echo
echo "<!-- diataxis: reference -->"
echo
echo "Recorded output for the docs site (issue #25) on macOS. The tutorial ran from one \`env -i HOME=<scratch>\` environment against the real Claude Code and Codex CLIs, so no agent could reach the real home. Paths show \`<scratch>\` for the scratch HOME and \`~/demo\` for the tutorial project."

heading "Environment"
block
echo "ks: $("$KS" --version 2>&1 | head -1)"
echo "claude: $(claude --version 2>&1 | head -1)"
echo "codex: $(codex --version 2>&1 | head -1)"
echo "git: $(git --version)"
echo "mdBook: $(python3 -I -c "import sys; sys.path.insert(0, '$REPO/scripts'); import docs_site; print(docs_site.MDBOOK_VERSION)") (pinned in scripts/docs_site.py, checksum verified on download)"
echo "python: $(python3 --version)"
echo "commit covered: $(git -C "$REPO" rev-parse --short HEAD) (the docs and site sources in this transcript are those of the commit before the one that adds this file)"
echo "scratch HOME: $SCRATCH"
endblock

heading "1. The tutorial, command for command"
para "These are the commands of the tutorial page, in order. The page shows this output. The one difference is the generated suffix after the \`@\` in the agent settings (\`ks-p-<hash>\`), which depends on the project folder."
block
cd "$PROJ" || exit 1
{
  printf '$ mkdir demo && cd demo && git init\n'
  git init -q . && echo "[exit $?]"
  run new --skill hello-skill
  cat > hello-skill/SKILL.md <<'S'
---
name: hello-skill
description: Greets the user and says which project the session is in.
---

Greet the user by saying hello, then name the current project folder.
S
  cat > hello-skill/ks.toml <<'S'
[package]
name = "hello-skill"
version = "0.1.0"
description = "Greets the user and names the current project."
S
  ( cd hello-skill && run check )
  run add hello-skill --path hello-skill
  run list
  run tree
  echo "--- ks.toml"
  cat ks.toml
  echo "--- ks.lock"
  cat ks.lock
  echo "--- .claude/settings.local.json"
  cat .claude/settings.local.json
  echo
  echo "--- .codex/config.toml"
  cat .codex/config.toml
  run sync
  run remove hello-skill
  run list
  echo "--- ks.toml after remove"
  cat ks.toml
} 2>&1 | tilde
endblock

heading "2. The real home was not touched"
para "The agent config hashes must be identical. The list of newer files holds only paths that other live processes write all day (other Claude Code and Codex sessions, sync and handoff tools, the OS keychain). No command here signs in, and every agent command ran under \`env -i HOME=<scratch>\`."
block
home_check
endblock

heading "3. Install from source"
para "The install page tells a reader to run \`cargo install --path crates/knacksack --locked\`. Recorded with a scratch install root:"
block
printf '$ cargo install --path crates/knacksack --locked --root <scratch>/cargo-root   (last lines)\n'
( cd "$REPO" && cargo install --path crates/knacksack --locked --root "$SCRATCH/cargo-root" --target-dir "$REPO/target/docs-install" 2>&1 | tail -3 ) | sed "s#$SCRATCH#<scratch>#g"
ls "$SCRATCH/cargo-root/bin"
"$SCRATCH/cargo-root/bin/ks" --version
endblock

heading "4. The agents' own commands that the migration page names"
para "Captured from the real CLIs under the scratch HOME. The subcommand names on the page are the ones in these listings."
block
for c in "claude plugin --help" "codex plugin --help"; do
  printf '$ %s   (subcommand names only)\n' "$c"
  # shellcheck disable=SC2086
  env -i HOME="$SCRATCH" PATH="$AGENT_PATH" $c 2>&1 | grep -E '^  (install|uninstall|update|list|marketplace|add|remove)[ |]' | cut -c1-70
done
for c in "claude plugin uninstall --help" "codex plugin remove --help"; do
  printf '$ %s   (the lines the page relies on)\n' "$c"
  # shellcheck disable=SC2086
  env -i HOME="$SCRATCH" PATH="$AGENT_PATH" $c 2>&1 | grep -E 'scope|PLUGIN@MARKETPLACE|--marketplace' | head -3 | cut -c1-110
done
endblock

heading "5. Build and checks"
para "The unit tests of the build script, then the build. The build stages only the pages listed in \`site/SUMMARY.md\`, checks the staged sources (links, the Diataxis marker, em dashes, emoji), runs the pinned mdBook, then checks the HTML, the colour pairs and the table CSS. Last, if Chrome or Chromium is found, it loads every page at 390 and 820 px and fails when a table or the page scrolls sideways (CI requires a browser)."
block
cd "$REPO" || exit 1
echo '$ python3 -I -m unittest discover -s scripts -p test_docs_site.py'
python3 -I -m unittest discover -s scripts -p test_docs_site.py 2>&1 | tail -4
echo '$ python3 -I scripts/docs_site.py build'
python3 -I scripts/docs_site.py build 2>&1 | grep -v "^downloading"
echo "--- the layout check against a copy of the site where code in tables cannot wrap"
NOWRAP="$SCRATCH/nowrap-site"
rm -rf "$NOWRAP"
cp -R target/docs-site "$NOWRAP"
for css in "$NOWRAP"/theme/knack-*.css; do
  printf '\n.content table code{white-space:nowrap !important;overflow-wrap:normal !important}\n' >> "$css"
done
python3 -I - "$NOWRAP" <<'PY'
import sys
sys.path.insert(0, "scripts")
import docs_site

problems = docs_site.layout_problems(sys.argv[1], docs_site.find_browser())
print(f"layout: {len(problems)} problem(s)")
for line in problems[:4]:
    print("  " + line)
PY
echo "--- CNAME in the built site"
cat target/docs-site/CNAME
echo "--- built pages"
find target/docs-site -maxdepth 1 -name '*.html' | sed 's#.*/##' | sort | tr '\n' ' '
echo
endblock

heading "6. Command reference drift test"
para "\`cargo test --test docs_commands\` fails when a visible command or a long flag is missing from \`docs/commands.md\`, or when a command listed in \`docs/planned.md\` stops exiting 3. It compares names only. It cannot tell whether the prose next to a flag is right. Passing run, then two deliberate breakages (each restored afterwards):"
block
echo '$ cargo test -p knacksack --test docs_commands'
cargo test -q --locked -p knacksack --test docs_commands 2>&1 | tail -3
cp docs/commands.md "$SCRATCH/commands.md.bak"
restore_commands() { cp "$SCRATCH/commands.md.bak" "$REPO/docs/commands.md"; }
trap restore_commands EXIT
trap 'exit 1' INT TERM HUP
sed 's/^| `--without <part>`/| `--withouX <part>`/' "$SCRATCH/commands.md.bak" > docs/commands.md
echo '--- after renaming one flag in docs/commands.md'
cargo test -q --locked -p knacksack --test docs_commands 2>&1 | grep -m2 "does not document\|, which .ks\|panicked"
sed 's/^## ks unyank/## ks unyankX/' "$SCRATCH/commands.md.bak" > docs/commands.md
echo '--- after renaming one command heading'
cargo test -q --locked -p knacksack --test docs_commands 2>&1 | grep -m1 "every visible command"
cp "$SCRATCH/commands.md.bak" docs/commands.md
trap - EXIT
echo '--- restored'
git diff --stat -- docs/commands.md | tail -1
endblock

heading "7. Hosting"
para "The built site contains a \`CNAME\` file with \`knacksack.doyled-it.com\`, and every link in it is relative, so the site works at that domain or under any path. There is no deploy job and no GitHub Pages setting has been changed. When the owner says go, the steps are:"
block
python3 -I -c "
import sys; sys.path.insert(0, '$REPO/scripts')
import docs_site
print('DNS record to add at the doyled-it.com DNS host:')
print('  ' + docs_site.dns_record(docs_site.DOMAIN, docs_site.GITHUB_OWNER))
"
cat <<'D'
GitHub settings, in the doyled-it/knacksack repository (not done):
  Settings > Pages > Build and deployment > Source: GitHub Actions
  Settings > Pages > Custom domain: knacksack.doyled-it.com
  Settings > Pages > Enforce HTTPS (available once the DNS record resolves)
Workflow change (not done): a deploy job using actions/upload-pages-artifact and
actions/deploy-pages, in a reviewed change of its own.
D
endblock

if [ -f "$PROOF_DIR/docs-site-notes.md" ]; then
  printf '\n'
  cat "$PROOF_DIR/docs-site-notes.md"
fi
