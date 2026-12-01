#!/bin/bash
# Copies the project-independent Claude Code agents and skills of this repository into
# another place: ~/.claude (all projects on this computer, the default) or another
# repository's .claude folder (pass its path).
set -euo pipefail
src="$(cd "$(dirname "$0")/../../.claude" && pwd)"
dest="${1:-$HOME}/.claude"
agents=(code-reviewer code-reviewer-safety code-reviewer-design planner coder-a coder-b)
skills=(team-review pair-coding)
mkdir -p "$dest/agents" "$dest/skills"
for a in "${agents[@]}"; do cp "$src/agents/$a.md" "$dest/agents/"; done
for s in "${skills[@]}"; do mkdir -p "$dest/skills/$s"; cp "$src/skills/$s/SKILL.md" "$dest/skills/$s/"; done
echo "Installed ${#agents[@]} agents and ${#skills[@]} skills into $dest"
