---
name: musiton-docs
description: Musiton's documentation rules — which file holds what, the style, and when to update it. Use whenever behaviour, structure or a decision changes.
---

# Documentation

- `docs/GUIDE.md`: what Musiton can do (one bullet per area, what to click), install, build, AI control. Written for users. New features go here.
- `README.md` and `README.de.md`: the short version in the layout all apps of the suite share (order of the headings stays). Same content in both; change them together, and only when a highlight, a download or a picture changes. Pictures: `docs/images/` (see `docs/README.md`).
- `ARCHITECTURE.md`: how the code is built **as it is now** — crates, threads, data structures, signal flow, the numbered rules. Update it in the same commit as a structural change.
- `ROADMAP.md`: phases and status; tick boxes at the end of a phase.
- `NOTES.md`: owner decisions (with the date and the owner's words where they matter), open issues, phase log. It is the project's memory: read it before work, write to it after every decision. Owner-approved sounds and songs are recorded there and must be kept.
- Every non-code folder has a short `README.md` (what lives there, how it is produced).
- English in all files. Answers to the owner are in German, short, in plain language (what to click, what you hear), with a list of anything that is not verified or that you would still correct.
- Doc comments on every public item; no commented-out code.
