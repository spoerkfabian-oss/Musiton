# AGENTS.md

Instructions for coding agents working on Musiton (a DAW in Rust). The binding rules are in
[`CLAUDE.md`](CLAUDE.md); read it, [`ARCHITECTURE.md`](ARCHITECTURE.md) (with its numbered
rules), [`ROADMAP.md`](ROADMAP.md) and [`NOTES.md`](NOTES.md) before changing anything.

- The owner does not program. Ask about unclear points before large tasks, answer in short
  German, explain results as what to click and what to hear, and list what is not verified.
- Skills in `.claude/skills/`: `musiton-check` (checks before a commit, seeing the app),
  `musiton-device` (new or changed instrument / effect), `musiton-docs` (which document holds
  what), `musiton-song-review` (improving songs with the music-theory agents).
- Agents in `.claude/agents/`:
  - Music (`agents/music/`, source repo `spoerkfabian-oss/ClaudeCode_Agents_Music`). Music theory (read-only): `harmony-coach`, `melody-coach`, `groove-coach`, `arrangement-coach`.
  - Genre experts: `edm-expert`, `hardstyle-expert`, `techno-expert`, `phonk-expert`, `tekk-expert`,
    `hiphop-expert`, `pop-expert`, `rock-expert`, `powermetal-expert`, `film-classical-expert`.
  - Sound makers: `preset-designer`, `instrument-builder`, `effect-chain-designer`, `drumkit-designer`.
  - Code (`agents/code/`, project-independent; source repo `spoerkfabian-oss/ClaudeCode_Agents_Coding`): `planner`,
    `code-reviewer` (always, after every change), `code-reviewer-safety` + `code-reviewer-design`
    (only in a team review on request, skill `team-review`), `coder-a` + `coder-b` (only for very
    big and difficult tasks, skill `pair-coding`).
  - The music agents share `.claude/music-basics.md`.
- `musiton --print-song <template|demo|file>` prints a song as text for review.
- Code from other projects is only a source of ideas when its licence is not MIT/Apache
  compatible (LYNX SHARE, Nota: AGPL; OpenDaw: GPL) — never copy it.
