#!/bin/sh
# Starts Musiton's MCP server for Claude Code (see .mcp.json): the already built binary
# when there is one (assistants give a server about 30 s to answer), else builds it.
cd "$(dirname "$0")/.." || exit 1
for b in target/debug/musiton-mcp target/release/musiton-mcp; do
  if [ -x "$b" ]; then exec "$b"; fi
done
exec cargo run -q -p musiton-app --bin musiton-mcp
