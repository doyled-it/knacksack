#!/bin/sh
# Source after sync-fixtures.sh. Begin with its versioned skill fixture.

part_repo() {
  make_repo "$1" skill 1.0.0
  PART_REPO="$SCRATCH/repo-work/$1"
  mkdir -p "$PART_REPO/.claude-plugin" "$PART_REPO/.codex-plugin"
  printf '{"name":"%s","version":"1.1.0","description":"Executable part proof"}\n' "$1" > "$PART_REPO/.claude-plugin/plugin.json"
  cp "$PART_REPO/.claude-plugin/plugin.json" "$PART_REPO/.codex-plugin/plugin.json"
}

release_parts() (
  cd "$1" || exit
  for file in ks.toml .claude-plugin/plugin.json .codex-plugin/plugin.json; do
    sed -E -i.bak "s/(\"?version\"? *[:=] *\")[0-9.]+/\1$2/" "$file"
    rm "$file.bak"
  done
  fixture_release "$1" "$2"
)

part_lsp() {
  printf '{"pyright-lsp":{"command":"/usr/bin/true","args":["--stdio"],"extensionToLanguage":{".py":"python"}}}\n' > "$1/.lsp.json"
}

part_frontmatter() {
  mkdir -p "$(dirname "$1")"
  cat > "$1" <<EOF
---
name: ${3:-review-code}
description: Review code for the proof.
hooks:
  PreToolUse:
    - hooks:
        - type: command
          command: /usr/bin/true $2
---
Review the change.
EOF
}

part_fixtures() {
  part_repo lsp-only
  part_lsp "$PART_REPO"
  release_parts "$PART_REPO" 1.1.0

  part_repo all-parts
  part_lsp "$PART_REPO"
  mkdir -p "$PART_REPO/hooks" "$PART_REPO/code" "$PART_REPO/monitors"
  printf 'export {};\n' > "$PART_REPO/code/mod.js"
  printf '#!/bin/sh\nexit 0\n' > "$PART_REPO/code/start.sh"
  chmod +x "$PART_REPO/code/start.sh"
  # shellcheck disable=SC2016
  printf '%s\n' '{"modules":["../code/mod.js"],"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"\"${PLUGIN_ROOT}/code/start.sh\""}]}]}}' > "$PART_REPO/hooks/hooks.json"
  printf '{"mcpServers":{"demo-mcp":{"command":"/usr/bin/true"}}}\n' > "$PART_REPO/.mcp.json"
  printf '[{"name":"demo-monitor","command":"/usr/bin/true","description":"Proof monitor"}]\n' > "$PART_REPO/monitors/monitors.json"
  printf '{"statusLine":{"type":"command","command":"/usr/bin/true"}}\n' > "$PART_REPO/settings.json"
  part_frontmatter "$PART_REPO/skills/review-code/SKILL.md" initial
  release_parts "$PART_REPO" 1.1.0

  part_repo agent-hook
  part_frontmatter "$PART_REPO/agents/review-code.md" ignored
  release_parts "$PART_REPO" 1.1.0

  part_repo skill-hook
  part_frontmatter "$PART_REPO/skills/review-code/SKILL.md" initial
  release_parts "$PART_REPO" 1.1.0

  part_repo skip-skill
  part_frontmatter "$PART_REPO/skills/review-code/SKILL.md" skipped
  part_frontmatter "$PART_REPO/skills/skip-skill/SKILL.md" kept skip-skill
  release_parts "$PART_REPO" 1.1.0

  part_repo loose-hook
  part_frontmatter "$PART_REPO/skills/loose-hook/reference.md" loose
  release_parts "$PART_REPO" 1.1.0

  part_repo bad-lsp
  printf '{"broken":\n' > "$PART_REPO/.lsp.json"
  release_parts "$PART_REPO" 1.1.0

  part_repo bad-yaml
  printf '%s\n' '---' 'hooks: [unfinished' '---' > "$PART_REPO/skills/bad-yaml/SKILL.md"
  release_parts "$PART_REPO" 1.1.0

  part_repo bad-settings
  printf '{"hooks":{}}\n' > "$PART_REPO/settings.json"
  release_parts "$PART_REPO" 1.1.0
  git_rewrite
}
