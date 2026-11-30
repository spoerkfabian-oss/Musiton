# AGENTS.md

Instructions for coding agents working on Musiton (a DAW in Rust). The binding rules are in
[`CLAUDE.md`](CLAUDE.md); read it, [`ARCHITECTURE.md`](ARCHITECTURE.md) (with its numbered
rules), [`ROADMAP.md`](ROADMAP.md) and [`NOTES.md`](NOTES.md) before changing anything.

- The owner does not program. Ask about unclear points before large tasks, answer in short
  German, explain results as what to click and what to hear, and list what is not verified.
- Skills in `.claude/skills/`: `musiton-check` (checks before a commit, seeing the app),
  `musiton-device` (new or changed instrument / effect), `musiton-docs` (which document holds
  what), `musiton-song-review` (improving songs with the music-theory agents).
- Agents in `.claude/agents/`: `harmony-coach`, `melody-coach`, `groove-coach`,
  `arrangement-coach` review songs read-only and suggest concrete note changes.
- `musiton --print-song <template|demo|file>` prints a song as text for review.
- Code from other projects is only a source of ideas when its licence is not MIT/Apache
  compatible (LYNX SHARE, Nota: AGPL; OpenDaw: GPL) — never copy it.
