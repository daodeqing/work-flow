param(
    [string]$Branch = "",
    [string]$RunId = "",
    [string]$DestDir = "",
    [string]$InstallTo = "",
    [switch]$IncludeRelay,
    [switch]$Rollback
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
if ([string]::IsNullOrWhiteSpace($DestDir)) {
    $DestDir = Join-Path $RepoRoot "target\cloud-dist"
}

if ($Rollback) {
    if ([string]::IsNullOrWhiteSpace($InstallTo)) {
        throw "-Rollback requires -InstallTo <directory containing WorkPlatform.prev.exe>"
    }
    $exePath = Join-Path $InstallTo "WorkPlatform.exe"
    $prevPath = Join-Path $InstallTo "WorkPlatform.prev.exe"
    $runningFallback = Join-Path $InstallTo "WorkPlatform.broken.exe"
    if (-not (Test-Path $prevPath)) {
        throw "Backup binary not found: $prevPath"
    }
    if (Test-Path $exePath) {
        if (Test-Path $runningFallback) { Remove-Item -Force $runningFallback }
        Move-Item -Path $exePath -Destination $runningFallback -Force
    }
    Copy-Item -Path $prevPath -Destination $exePath -Force
    Write-Host "[pull_build] Rolled back WorkPlatform.exe from $prevPath" -ForegroundColor Green
    exit 0
}

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    throw "GitHub CLI (gh) is required on PATH. Install GitHub CLI or use Desktop Settings."
}

Push-Location $RepoRoot
try {
    if ([string]::IsNullOrWhiteSpace($RunId)) {
        if ([string]::IsNullOrWhiteSpace($Branch)) {
            $Branch = (git rev-parse --abbrev-ref HEAD).Trim()
        }
        Write-Host "[pull_build] Querying latest green run on branch '$Branch'..."
        $runsJson = gh run list --branch $Branch --status success --limit 15 --json databaseId,workflowName,headSha,createdAt,url
        $runs = $runsJson | ConvertFrom-Json
        $chosen = $runs | Where-Object {
            $_.workflowName -eq "Hybrid Cloud Release Build" -or $_.workflowName -eq "CI"
        } | Select-Object -First 1
        if (-not $chosen) {
            throw "No successful workflow run found on branch '$Branch'."
        }
        $RunId = [string]$chosen.databaseId
        Write-Host "[pull_build] Matched run #$RunId ($($chosen.workflowName) @ $($chosen.headSha.Substring(0,8)))"
    }

    if (Test-Path $DestDir) {
        Remove-Item -Recurse -Force $DestDir
    }
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null

    Write-Host "[pull_build] Downloading WorkPlatform-windows-x64 from run #$RunId..."
    gh run download $RunId -n "WorkPlatform-windows-x64" -D $DestDir

    if ($IncludeRelay) {
        Write-Host "[pull_build] Downloading wp-relay-linux-musl..."
        gh run download $RunId -n "wp-relay-linux-musl" -D (Join-Path $DestDir "relay")
    }

    $sumsFile = Join-Path $DestDir "SHA256SUMS.txt"
    if (-not (Test-Path $sumsFile)) {
        throw "Verification failed: SHA256SUMS.txt missing from downloaded artifact."
    }

    Write-Host "[pull_build] Verifying SHA-256 checksums..."
    $lines = Get-Content $sumsFile | Where-Object { $_.Trim() -ne "" }
    $verified = 0
    foreach ($line in $lines) {
        if ($line -match "^([0-9a-fA-F]{64})\s+\*?(.+)$") {
            $expected = $Matches[1].ToLowerInvariant()
            $fileName = $Matches[2].Trim()
            $targetFile = Join-Path $DestDir $fileName
            if (Test-Path $targetFile) {
                $actual = (Get-FileHash $targetFile -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($actual -ne $expected) {
                    throw "SHA-256 mismatch for ${fileName}: expected $expected, got $actual"
                }
                $verified += 1
            }
        }
    }
    if ($verified -eq 0) {
        throw "No matching files verified against SHA256SUMS.txt."
    }
    Write-Host "[pull_build] Verified $verified artifact checksum(s) OK." -ForegroundColor Green

    $zipPath = Join-Path $DestDir "WorkPlatform-windows-x64.zip"
    if (-not (Test-Path (Join-Path $DestDir "WorkPlatform.exe")) -and (Test-Path $zipPath)) {
        Expand-Archive -Path $zipPath -DestinationPath $DestDir -Force
    }

    if (-not [string]::IsNullOrWhiteSpace($InstallTo)) {
        New-Item -ItemType Directory -Force -Path $InstallTo | Out-Null
        $srcExe = Join-Path $DestDir "WorkPlatform.exe"
        $dstExe = Join-Path $InstallTo "WorkPlatform.exe"
        $prevExe = Join-Path $InstallTo "WorkPlatform.prev.exe"
        if (-not (Test-Path $srcExe)) {
            throw "WorkPlatform.exe missing after extract in $DestDir"
        }
        if (Test-Path $dstExe) {
            if (Test-Path $prevExe) { Remove-Item -Force $prevExe }
            Move-Item -Path $dstExe -Destination $prevExe -Force
        }
        Copy-Item -Path $srcExe -Destination $dstExe -Force
        $srcMcp = Join-Path $DestDir "wp-mcp.exe"
        if (Test-Path $srcMcp) {
            $dstMcp = Join-Path $InstallTo "wp-mcp.exe"
            Copy-Item -Path $srcMcp -Destination $dstMcp -Force
        }
        Write-Host "[pull_build] Installed safely to $InstallTo (backup: $prevExe). Restart WorkPlatform.exe to use new build." -ForegroundColor Green
    }
} finally {
    Pop-Location
}
