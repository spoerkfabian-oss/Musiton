# scripts/

Helper scripts.

| File | What it does |
|---|---|
| `musiton-mcp.sh` | Starts the MCP server for Claude Code in this repository (`.mcp.json`): the built binary if there is one, else `cargo run`. |
| `test-mcp.ps1` | Windows: checks that `musiton-mcp.exe` answers `initialize` and a `get_state` tool call while Musiton runs (PASS / FAIL). Shipped in the portable folder; run by `windows-test.yml`. |
| `make-claude-plugin.ps1` | Windows: packs `musiton-mcp.exe` with `packaging/claude-plugin/` into `musiton-claude-plugin.zip` (see that folder's README). Run by `installer.yml`. |
| `make-linux-packages.sh` | Linux: packs the release binaries into a `.deb` (Ubuntu, Zorin), an `.rpm` (Fedora) and a portable `.tar.gz` in `target/packages/` (files from `packaging/linux/`). Run by `installer.yml`. |
