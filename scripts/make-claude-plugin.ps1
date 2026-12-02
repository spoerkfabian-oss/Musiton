# Packs musiton-mcp.exe as a Claude plugin (Claude Desktop / Cowork and Claude Code):
# the plugin files from packaging/claude-plugin plus the exe, zipped with the plugin at
# the archive root. The exe is found through ${CLAUDE_PLUGIN_ROOT}, so the zip holds no
# user paths.
#   powershell -ExecutionPolicy Bypass -File scripts\make-claude-plugin.ps1 -Exe <musiton-mcp.exe> -Out <folder>
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot '..\packaging\claude-plugin'
$stage = Join-Path ([System.IO.Path]::GetTempPath()) "musiton-plugin-$PID"
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $source '.claude-plugin') $stage -Recurse
Copy-Item (Join-Path $source '.mcp.json') $stage
Copy-Item $Exe (Join-Path $stage 'musiton-mcp.exe')
New-Item -ItemType Directory -Force $Out | Out-Null
$zip = Join-Path $Out 'musiton-claude-plugin.zip'
Remove-Item $zip -ErrorAction SilentlyContinue
# Compress-Archive skips names starting with a dot on some PowerShell versions; ZipFile
# keeps .claude-plugin and .mcp.json.
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip)
Remove-Item -Recurse -Force $stage
Write-Host "wrote $zip"
