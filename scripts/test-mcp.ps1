# Checks that Musiton's MCP server answers a tool call: pipes initialize,
# notifications/initialized and tools/call get_state into musiton-mcp.exe and waits for
# the answers. Musiton must be running with AI control on (Options -> Settings ->
# "Allow an AI assistant to edit the song", or Musiton.exe --remote-control).
#   powershell -ExecutionPolicy Bypass -File test-mcp.ps1 [-Exe path\to\musiton-mcp.exe]
# Exit code 0 when get_state answered with a result, 1 otherwise.
param(
    [string]$Exe = (Join-Path $PSScriptRoot 'musiton-mcp.exe'),
    [int]$TimeoutSeconds = 10
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { Write-Host "FAIL: $Exe not found (use -Exe)"; exit 1 }

$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = (Resolve-Path $Exe).Path
$info.UseShellExecute = $false
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$info.CreateNoWindow = $true
$p = [System.Diagnostics.Process]::Start($info)
$stderr = $p.StandardError.ReadToEndAsync()

function Send([string]$json) { $p.StandardInput.WriteLine($json); $p.StandardInput.Flush() }
function Answer([int]$id) {
    $until = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $until) {
        $read = $p.StandardOutput.ReadLineAsync()
        $left = [int]($until - (Get-Date)).TotalMilliseconds
        if ($left -le 0 -or -not $read.Wait($left)) { return $null }
        if ($null -eq $read.Result) { return $null }
        $msg = $read.Result | ConvertFrom-Json
        if ($msg.id -eq $id) { return $msg }
    }
    return $null
}

$ok = $false
try {
    Send '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test-mcp","version":"1"}}}'
    $init = Answer 1
    if (-not $init) { throw "no answer to initialize within $TimeoutSeconds s" }
    Write-Host "initialize: $($init.result.serverInfo.name) $($init.result.serverInfo.version)"
    Send '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    $began = Get-Date
    Send '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_state","arguments":{}}}'
    $call = Answer 2
    $secs = [math]::Round(((Get-Date) - $began).TotalSeconds, 2)
    if (-not $call) { throw "no answer to tools/call get_state within $TimeoutSeconds s" }
    if ($call.error) { throw "get_state answered with an error after $secs s: $($call.error.message)" }
    if ($call.result.isError) { throw "get_state failed after $secs s: $($call.result.content[0].text)" }
    $text = $call.result.content[0].text
    Write-Host "get_state answered in $secs s: $($text.Substring(0, [math]::Min(200, $text.Length)))"
    $ok = $true
} catch {
    Write-Host "FAIL: $_"
} finally {
    $p.StandardInput.Close()
    if (-not $p.WaitForExit(3000)) { $p.Kill() }
    $err = $stderr.Result
    if ($err) { Write-Host "server log: $($err.Trim())" }
}
if ($ok) { Write-Host 'PASS'; exit 0 } else { exit 1 }
