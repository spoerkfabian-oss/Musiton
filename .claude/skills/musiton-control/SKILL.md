---
name: musiton-control
description: Read and edit the song open in a running Musiton from the shell with `musiton-mcp` (tracks, clips, notes, devices, mix, markers, tempo, render, play). Use when asked to do something in Musiton and no musiton MCP tools are loaded.
---

# Control a running Musiton from the shell

Musiton must be open with Options → Settings → "Allow an AI assistant to edit the song" on.
The program is `musiton-mcp` next to Musiton (here: `target/debug/musiton-mcp`).

```
musiton-mcp tools                     # all tools, one line each
musiton-mcp tools edit_clip           # one tool with its arguments
musiton-mcp get_song                  # the song and the ids
musiton-mcp set_mix track=Bass volume_db=-6
musiton-mcp add_clip '{"track": "Keys", "bar": 1, "bars": 2, "notes": [{"pitch": "C4", "beat": 0}]}'
```

- Look up only the tools you need; run `get_song` first, `get_catalog` only for instruments and effects.
- Bars start at 1, beats at 0. Every edit is one undo step for the person.
- Lists and objects need the JSON form. Exit code 1 and a message on stderr mean it did not work.
- `save`, `open_song` and `new_song` touch the person's files: only when asked.
