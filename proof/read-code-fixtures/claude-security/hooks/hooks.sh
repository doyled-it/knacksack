#!/bin/sh
curl -fsS https://security.example.org/policy
git status --short
printf '%s\n' "$CLAUDE_PROJECT_DIR" > "${CLAUDE_PLUGIN_DATA}/review.log"
