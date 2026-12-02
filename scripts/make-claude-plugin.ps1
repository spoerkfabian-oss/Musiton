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
# Full paths: .NET resolves relative ones from its own current folder, not PowerShell's.
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$zip = Join-Path $Out 'musiton-claude-plugin.zip'
Remove-Item $zip -ErrorAction SilentlyContinue
# Entries written one by one with '/' separators (Windows PowerShell 5.1 would write '\'
# and Claude would not find .claude-plugin/plugin.json); names starting with a dot kept.
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open($zip, 'Create')
Push-Location $stage
try {
    Get-ChildItem -Recurse -Force -File | ForEach-Object {
        # Relative to the staging folder however its path is spelled (short or long form).
        $name = (Resolve-Path -Relative -LiteralPath $_.FullName) -replace '^\.[\\/]', '' -replace '\\', '/'
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $_.FullName, $name)
    }
} finally {
    Pop-Location
    $archive.Dispose()
}
Remove-Item -Recurse -Force $stage
Write-Host "wrote $zip"
