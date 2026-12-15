#!/bin/sh
# Build the git fixtures the #15 transcript installs from. Source this file.
#
# make_repo <name> <kind> <version>: commit one plugin folder into the bare
# repository $SCRATCH/repos/<name>.git and tag it v<version>. kind is
# "hooky" (a skill, a hook and a stdio MCP server), "powers" (the same plugin
# with a declared hook table), or "skill" (a bare skill).

make_repo() {
  name=$1 kind=$2 version=$3
  work=$SCRATCH/repo-work/$name
  bare=$SCRATCH/repos/$name.git
  if [ ! -d "$bare" ]; then
    mkdir -p "$SCRATCH/repos" "$work"
    git init -q --bare "$bare"
    git -C "$work" init -q -b main
    git -C "$work" remote add origin "$bare"
  fi
  find "$work" -mindepth 1 -maxdepth 1 -not -name .git -exec rm -rf {} +
  case $kind in
    hooky | powers)
      mkdir -p "$work/.claude-plugin" "$work/.codex-plugin" "$work/skills/$name" "$work/hooks" "$work/bin"
      cat > "$work/.claude-plugin/plugin.json" <<J
{ "name": "$name", "version": "$version", "description": "Fixture plugin with a hook and an MCP server" }
J
      cat > "$work/.codex-plugin/plugin.json" <<J
{ "name": "$name", "version": "$version", "description": "Fixture plugin with a hook and an MCP server", "skills": "./skills/" }
J
      printf -- '---\nname: %s\ndescription: Fixture skill for the sync transcript.\n---\nSay hello.\n' "$name" > "$work/skills/$name/SKILL.md"
      # 1.0.0 runs the script bare; later versions add a flag, so an update changes the hook.
      flag=""
      [ "$version" = "1.0.0" ] || flag=" --quiet"
      cat > "$work/hooks/hooks.json" <<J
{ "hooks": { "SessionStart": [ { "hooks": [ { "type": "command", "command": "\"\${PLUGIN_ROOT}/bin/demo-hook.sh\"$flag" } ] } ] } }
J
      printf '#!/bin/sh\necho "hook %s $1"\n' "$version" > "$work/bin/demo-hook.sh"
      chmod +x "$work/bin/demo-hook.sh"
      sed "s/@VERSION@/$version/g" "$PROOF_DIR/fixture/marketplace/plugins/proofkit/bin/proof-mcp.py" > "$work/bin/mcp-server.py"
      chmod +x "$work/bin/mcp-server.py"
      cat > "$work/.mcp.json" <<J
{ "mcpServers": { "demo-mcp": { "command": "python3", "args": ["\${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py"] } } }
J
      if [ "$kind" = powers ]; then
        cat > "$work/ks.toml" <<T
[package]
name = "$name"
version = "$version"

[hooks."hooks/hooks.json:session_start:0:0"]
net = ["example.test"]
exec = ["git"]
T
      fi
      ;;
    skill)
      mkdir -p "$work/skills/$name"
      printf -- '---\nname: %s\ndescription: Fixture skill, version %s.\n---\nSay hello.\n' "$name" "$version" > "$work/skills/$name/SKILL.md"
      printf '[package]\nname = "%s"\nversion = "%s"\n' "$name" "$version" > "$work/ks.toml"
      ;;
  esac
  fixture_release "$work" "$version"
}

fixture_commit() {
  git -C "$1" -c core.hooksPath=/dev/null -c commit.gpgsign=false \
    -c user.name=fixture -c user.email=fixture@example.test commit -q -m "$2"
}

fixture_release() {
  git -C "$1" add -A && fixture_commit "$1" "release $2" &&
    git -C "$1" -c tag.gpgsign=false tag "v$2" &&
    git -C "$1" -c core.hooksPath=/dev/null push -q origin main "v$2"
}

# Make https://example.test/<name>.git resolve to the local bare repository.
# The production git runner allows only network-style transports, so the
# fixtures go through an ssh:// URL whose "ssh" command is a small script that
# serves the matching bare repository.
git_rewrite() {
  cat > "$SCRATCH/ssh-fixture" <<S
#!/bin/sh
host=\$1
name=\${host#fixture-}
exec git upload-pack "$SCRATCH/repos/\$name.git"
S
  chmod +x "$SCRATCH/ssh-fixture"
  {
    printf '[ssh]\n\tvariant = simple\n[core]\n\tsshCommand = %s\n' "$SCRATCH/ssh-fixture"
    for bare in "$SCRATCH"/repos/*.git; do
      name=$(basename "$bare" .git)
      printf '[url "ssh://fixture-%s/%s"]\n\tinsteadOf = https://example.test/%s.git\n' "$name" "$name" "$name"
    done
  } > "$SCRATCH/.gitconfig"
}
