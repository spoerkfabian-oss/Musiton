---
name: musiton-song-review
description: Review and improve a Musiton song or genre template with the four music-theory agents (harmony-coach, melody-coach, groove-coach, arrangement-coach). Use when writing a new template or demo song, when the owner says a song sounds boring or wrong, or before presenting a song.
---

# Song review

1. Print the song: `cargo run -q -p musiton-app -- --print-song "<name>"` and read NOTES.md for owner decisions about it. Owner-approved songs and sounds change only when the owner asks.
2. Run the four agents **in parallel**, each with the song name and what the owner wants from it: `harmony-coach`, `melody-coach`, `groove-coach`, `arrangement-coach`.
3. Merge their reports: drop suggestions that contradict an owner decision, resolve conflicts (e.g. a new chord vs. the melody note over it), and order the rest by impact.
4. Before changing an approved song, ask the owner (short, in German, with the 3–5 best suggestions). For new or unapproved material, apply the changes, re-print the song and render it to check levels.
5. Record what changed and why in NOTES.md.
