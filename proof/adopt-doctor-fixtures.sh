#!/bin/sh
# Fixtures for the adopt and doctor transcript. Source this file after sync-fixtures.sh.
#
# make_marketplace_repo: a git marketplace with three skill plugins (demo, notes, projy),
# described for both agents, committed and tagged v1.0.0 in $SCRATCH/repos/mk.git.
# make_local_marketplace: a directory marketplace with one plugin (localp) for Claude Code.

make_marketplace_repo() {
  work=$SCRATCH/repo-work/mk
  mkdir -p "$work/.claude-plugin" "$work/.agents/plugins" "$SCRATCH/repos"
  git init -q --bare "$SCRATCH/repos/mk.git"
  git -C "$work" init -q -b main
  git -C "$work" remote add origin "$SCRATCH/repos/mk.git"
  claude_entries="" codex_entries=""
  for name in demo notes projy; do
    mkdir -p "$work/plugins/$name/.claude-plugin" "$work/plugins/$name/.codex-plugin" "$work/plugins/$name/skills/$name"
    printf '{ "name": "%s", "version": "1.0.0", "description": "Fixture plugin %s" }\n' "$name" "$name" > "$work/plugins/$name/.claude-plugin/plugin.json"
    printf '{ "name": "%s", "version": "1.0.0", "description": "Fixture plugin %s", "skills": "./skills/" }\n' "$name" "$name" > "$work/plugins/$name/.codex-plugin/plugin.json"
    printf -- '---\nname: %s\ndescription: Fixture skill %s.\n---\nSay hello.\n' "$name" "$name" > "$work/plugins/$name/skills/$name/SKILL.md"
    claude_entries="$claude_entries{ \"name\": \"$name\", \"source\": \"./plugins/$name\", \"description\": \"Fixture $name\", \"version\": \"1.0.0\" },"
    codex_entries="$codex_entries{ \"name\": \"$name\", \"source\": { \"source\": \"local\", \"path\": \"./plugins/$name\" }, \"policy\": { \"installation\": \"AVAILABLE\", \"authentication\": \"ON_INSTALL\" }, \"category\": \"Productivity\" },"
  done
  printf '{ "name": "mk-market", "owner": { "name": "fixture" }, "plugins": [%s] }\n' "${claude_entries%,}" > "$work/.claude-plugin/marketplace.json"
  printf '{ "name": "mk-market", "plugins": [%s] }\n' "${codex_entries%,}" > "$work/.agents/plugins/marketplace.json"
  git -C "$work" add -A
  git -C "$work" -c user.name=fixture -c user.email=fixture@example.invalid commit -q -m "release 1.0.0"
  git -C "$work" tag v1.0.0
  git -C "$work" push -q origin main v1.0.0
}

make_local_marketplace() {
  dir=$SCRATCH/localmk
  mkdir -p "$dir/.claude-plugin" "$dir/plugins/localp/.claude-plugin" "$dir/plugins/localp/skills/localp"
  printf '{ "name": "local-market", "owner": { "name": "fixture" }, "plugins": [ { "name": "localp", "source": "./plugins/localp", "description": "Fixture local plugin", "version": "1.0.0" } ] }\n' > "$dir/.claude-plugin/marketplace.json"
  printf '{ "name": "localp", "version": "1.0.0", "description": "Fixture local plugin" }\n' > "$dir/plugins/localp/.claude-plugin/plugin.json"
  printf -- '---\nname: localp\ndescription: Fixture local skill.\n---\nSay hello.\n' > "$dir/plugins/localp/skills/localp/SKILL.md"
}
