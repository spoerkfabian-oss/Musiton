# packaging/claude-plugin/

The Claude plugin for Musiton: it lets Claude (Claude Desktop / Cowork and Claude Code) read and edit the song open in a running Musiton through the `musiton-mcp` MCP server.

| File | What it is |
|---|---|
| `.claude-plugin/plugin.json` | Plugin manifest (name, version, description). |
| `.mcp.json` | Starts `musiton-mcp.exe` from the plugin's own folder (`${CLAUDE_PLUGIN_ROOT}`) as a stdio MCP server. |

`scripts/make-claude-plugin.ps1` zips these two files together with `musiton-mcp.exe` into `musiton-claude-plugin.zip`. The installer build (`.github/workflows/installer.yml`) does this for every build and puts the zip into the portable folder as `plugin\musiton-claude-plugin.zip`.

## Installing it in the Claude Desktop app
1. Start Musiton and turn on **Options → Settings → "Allow an AI assistant to edit the song"**.
2. In the Claude Desktop app open **Customize** (left sidebar) → **Plugins** → **Add** → **Upload plugin**, and choose `plugin\musiton-claude-plugin.zip` from the Musiton folder.
3. Start a new Cowork session (or restart the app) and ask Claude, for example, "What is playing in Musiton?". Claude then calls the `musiton` tools (`get_state`, `get_song`, …).

The plugin's MCP server is a local program: Claude runs it in Cowork sessions and in Claude Code on this computer, not in plain chats on claude.ai. After an update of Musiton, upload the new zip again to get the new server.

## Claude Code
Either install the same zip as a plugin, or register the server directly:

```
claude mcp add musiton -- "C:\path\to\Musiton\musiton-mcp.exe"
```

## Checking the connection
`scripts/test-mcp.ps1` (also in the portable folder as `test-mcp.ps1`) sends `initialize` and a `get_state` call to `musiton-mcp.exe` and prints PASS when Musiton answered. If Musiton is closed or does not answer within 5 s, the server returns an error such as "Musiton not reachable on port 64035: …" instead of waiting.
