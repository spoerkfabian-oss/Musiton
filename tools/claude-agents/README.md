# Claude agents for every project

The code agents in `.claude/agents/` (`code-reviewer`, `code-reviewer-safety`, `code-reviewer-design`, `planner`, `coder-a`, `coder-b`) and the skills `team-review` and `pair-coding` in `.claude/skills/` do not depend on Musiton: they read the rules of whatever project they run in (`CLAUDE.md`). Musiton uses them directly from `.claude/`.

`install.sh` copies them elsewhere:
- `tools/claude-agents/install.sh` → into `~/.claude` (every project on this computer; Claude Code cloud sessions start without it, so use the next form there).
- `tools/claude-agents/install.sh /path/to/other-repo` → into that repository's `.claude/` (commit them there).

How they are meant to be used (owner decision 2026-12-01): `planner` plans non-trivial tasks; one `code-reviewer` checks a change; all three reviewers compare their findings (`team-review`) only when asked; `coder-a` + `coder-b` work together (`pair-coding`) only on very big and difficult tasks.

The music agents (genre experts, sound designers) are Musiton-specific and are not copied.
