param(
    [string]$HubBin = "",
    [string]$RelayBin = "",
    [double]$SampleSeconds = 1.5,
    [double]$LimitMiB = 25.0,
    [double]$CpuLimitPct = 5.0,
    [switch]$SkipBuild,
    [switch]$Json
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($HubBin)) {
    $HubBin = Join-Path $RepoRoot "target\release\wp-hub.exe"
}
if ([string]::IsNullOrWhiteSpace($RelayBin)) {
    $RelayBin = Join-Path $RepoRoot "target\release\wp-relay.exe"
}

if (-not $SkipBuild -and ((-not (Test-Path $HubBin)) -or (-not (Test-Path $RelayBin)))) {
    . (Join-Path $PSScriptRoot "env.ps1")
    $distHub = Join-Path $RepoRoot "web\dist\index.html"
    $distRelay = Join-Path $RepoRoot "web\dist-relay\index.html"
    if (-not (Test-Path $distHub)) {
        & pnpm.cmd --dir (Join-Path $RepoRoot "web") build
        if ($LASTEXITCODE -ne 0) { throw "web build failed" }
    }
    if (-not (Test-Path $distRelay)) {
        & pnpm.cmd --dir (Join-Path $RepoRoot "web") build:relay
        if ($LASTEXITCODE -ne 0) { throw "web build:relay failed" }
    }
    Push-Location $RepoRoot
    try {
        & cargo build --release -p wp-hub -p wp-relay
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $HubBin)) { throw "Missing wp-hub binary: $HubBin" }
if (-not (Test-Path $RelayBin)) { throw "Missing wp-relay binary: $RelayBin" }

function Get-FreeTcpPort {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
    $listener.Stop()
    return $port
}

function Wait-HttpOk([string]$Url, [int]$TimeoutSec = 15) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        try {
            $resp = Invoke-RestMethod -Uri $Url -Method Get -TimeoutSec 2
            return $resp
        } catch {
            Start-Sleep -Milliseconds 150
        }
    }
    throw "Timed out waiting for $Url"
}

function Measure-Footprint([int]$ProcessId, [double]$DurationSec) {
    $p0 = Get-Process -Id $ProcessId -ErrorAction Stop
    $cpu0 = $p0.TotalProcessorTime.TotalSeconds
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Milliseconds ([int]([Math]::Max(200, $DurationSec * 1000)))
    $sw.Stop()
    $p1 = Get-Process -Id $ProcessId -ErrorAction Stop
    $cpu1 = $p1.TotalProcessorTime.TotalSeconds
    $cores = [Math]::Max(1, [Environment]::ProcessorCount)
    $cpuPct = (($cpu1 - $cpu0) / [Math]::Max(0.01, $sw.Elapsed.TotalSeconds) / $cores) * 100.0
    return [pscustomobject]@{
        pid        = $ProcessId
        rss_bytes  = [int64]$p1.WorkingSet64
        rss_mib    = [Math]::Round($p1.WorkingSet64 / 1MB, 3)
        priv_mib   = [Math]::Round($p1.PrivateMemorySize64 / 1MB, 3)
        cpu_pct    = [Math]::Round($cpuPct, 3)
    }
}

$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("wp_rss_" + [Guid]::NewGuid().ToString("N").Substring(0, 10))
$relayProc = $null
$hubProc = $null

$savedEnv = @{}
$overrideKeys = @(
    "WP_ISOLATED_CLIENTS", "WP_NO_GUI_OPEN", "WP_RELAY_LISTEN", "WP_RELAY_DB_PATH",
    "WP_RELAY_TOKEN_HASH", "WP_RELAY_SYNC_INTERVAL_SEC", "WP_ANTIGRAVITY_DIR",
    "WP_CODEX_DIR", "WP_CINDY_DIR", "WP_CINDY_GLOBAL_DIR", "WP_CLAUDE_DIR",
    "WP_AGENTS_HUB_DIR", "WP_HERMES_DIR", "WP_T3_DIR"
)
foreach ($k in $overrideKeys) {
    $savedEnv[$k] = [Environment]::GetEnvironmentVariable($k, "Process")
}

try {
    $relayDir = Join-Path $tempRoot "relay"
    $hubDir = Join-Path $tempRoot "hub"
    $clientRoot = Join-Path $tempRoot "clients"
    New-Item -ItemType Directory -Force -Path $relayDir, $hubDir, $clientRoot | Out-Null

    $relayPort = Get-FreeTcpPort
    $hubPort = Get-FreeTcpPort

    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $syntheticSeed = [System.Text.Encoding]::UTF8.GetBytes("wp-synthetic-rss-probe-" + [Guid]::NewGuid().ToString("N"))
        $hashBytes = $sha.ComputeHash($syntheticSeed)
        $tokenHash = -join ($hashBytes | ForEach-Object { $_.ToString("x2") })
    } finally {
        $sha.Dispose()
    }

    $env:WP_ISOLATED_CLIENTS = "1"
    $env:WP_NO_GUI_OPEN = "1"
    $env:WP_RELAY_SYNC_INTERVAL_SEC = "0"
    $env:WP_ANTIGRAVITY_DIR = Join-Path $clientRoot "ag"
    $env:WP_CODEX_DIR = Join-Path $clientRoot "codex"
    $env:WP_CINDY_DIR = Join-Path $clientRoot "cindy"
    $env:WP_CINDY_GLOBAL_DIR = Join-Path $clientRoot "cindy_global"
    $env:WP_CLAUDE_DIR = Join-Path $clientRoot "claude"
    $env:WP_AGENTS_HUB_DIR = Join-Path $clientRoot "agents"
    $env:WP_HERMES_DIR = Join-Path $clientRoot "hermes"
    $env:WP_T3_DIR = Join-Path $clientRoot "t3"

    $relayDb = Join-Path $relayDir "relay.db"
    $env:WP_RELAY_LISTEN = "127.0.0.1:$relayPort"
    $env:WP_RELAY_DB_PATH = $relayDb
    $env:WP_RELAY_TOKEN_HASH = $tokenHash

    $relayProc = Start-Process -FilePath $RelayBin -WorkingDirectory $relayDir -PassThru -WindowStyle Hidden
    $null = Wait-HttpOk "http://127.0.0.1:$relayPort/healthz"

    $hubArgs = @("--data-dir", $hubDir, "--host", "127.0.0.1", "--port", "$hubPort")
    $hubProc = Start-Process -FilePath $HubBin -ArgumentList $hubArgs -WorkingDirectory $hubDir -PassThru -WindowStyle Hidden
    $hubHealth = Wait-HttpOk "http://127.0.0.1:$hubPort/api/v1/health"

    $relayFp = Measure-Footprint -ProcessId $relayProc.Id -DurationSec $SampleSeconds
    $hubFp = Measure-Footprint -ProcessId $hubProc.Id -DurationSec $SampleSeconds

    $limitBytes = [int64]($LimitMiB * 1MB)
    $passed = ($relayFp.rss_bytes -lt $limitBytes) -and
              ($hubFp.rss_bytes -lt $limitBytes) -and
              ($relayFp.cpu_pct -le $CpuLimitPct) -and
              ($hubFp.cpu_pct -le $CpuLimitPct)

    $result = [pscustomobject]@{
        passed         = $passed
        limit_mib      = $LimitMiB
        cpu_limit_pct  = $CpuLimitPct
        sample_sec     = $SampleSeconds
        wp_hub         = [pscustomobject]@{
            pid          = $hubFp.pid
            rss_bytes    = $hubFp.rss_bytes
            rss_mib      = $hubFp.rss_mib
            priv_mib     = $hubFp.priv_mib
            api_rss_mib  = [Math]::Round(([int64]$hubHealth.rss_bytes) / 1MB, 3)
            cpu_pct      = $hubFp.cpu_pct
        }
        wp_relay       = $relayFp
    }

    if ($Json) {
        $result | ConvertTo-Json -Depth 4
    } else {
        Write-Host ("wp-hub   PID={0} RSS={1} MiB (Private={2} MiB, API={3} MiB) CPU={4}%" -f `
            $result.wp_hub.pid, $result.wp_hub.rss_mib, $result.wp_hub.priv_mib, $result.wp_hub.api_rss_mib, $result.wp_hub.cpu_pct)
        Write-Host ("wp-relay PID={0} RSS={1} MiB (Private={2} MiB) CPU={3}%" -f `
            $result.wp_relay.pid, $result.wp_relay.rss_mib, $result.wp_relay.priv_mib, $result.wp_relay.cpu_pct)
        Write-Host ("Threshold check: RSS < {0} MiB AND CPU <= {1}% -> passed={2}" -f $LimitMiB, $CpuLimitPct, $passed)
    }

    if (-not $passed) {
        throw "Footprint threshold exceeded (LimitMiB=$LimitMiB, CpuLimitPct=$CpuLimitPct)"
    }
} finally {
    if ($hubProc -and -not $hubProc.HasExited) {
        Stop-Process -Id $hubProc.Id -Force -ErrorAction SilentlyContinue
        $null = $hubProc.WaitForExit(3000)
    }
    if ($relayProc -and -not $relayProc.HasExited) {
        Stop-Process -Id $relayProc.Id -Force -ErrorAction SilentlyContinue
        $null = $relayProc.WaitForExit(3000)
    }
    foreach ($k in $overrideKeys) {
        [Environment]::SetEnvironmentVariable($k, $savedEnv[$k], "Process")
    }
    if (Test-Path $tempRoot) {
        Remove-Item -Path $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
