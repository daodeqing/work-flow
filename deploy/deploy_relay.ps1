param(
    [Parameter(Mandatory = $true)]
    [string]$ServerHost,
    [string]$User = "ubuntu",
    [int]$SshPort = 22,
    [string]$RelayListen = "127.0.0.1:18430",
    [string]$Token = "",
    [switch]$SkipBuild,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$MuslTarget = "x86_64-unknown-linux-musl"
$RelayBin = Join-Path $RepoRoot "target\$MuslTarget\release\wp-relay"
$ServiceTemplate = Join-Path $PSScriptRoot "wp-relay.service"

if (-not $SkipBuild) {
    . (Join-Path $RepoRoot "scripts\env.ps1")
    $zigDir = "D:\tools\work platform\zig"
    if ((Test-Path $zigDir) -and (-not ($env:PATH -split ';' | Where-Object { $_ -eq $zigDir }))) {
        $env:PATH = "$zigDir;$env:PATH"
    }

    if ($DryRun) {
        Write-Host "[DryRun] Would build web/dist-relay via pnpm.cmd --dir web build:relay"
        Write-Host "[DryRun] Would cross-compile wp-relay via cargo zigbuild --release --target $MuslTarget -p wp-relay"
    } else {
        & pnpm.cmd --dir (Join-Path $RepoRoot "web") build:relay
        if ($LASTEXITCODE -ne 0) { throw "web build:relay failed" }
        Push-Location $RepoRoot
        try {
            & cargo zigbuild --release --target $MuslTarget -p wp-relay
            if ($LASTEXITCODE -ne 0) { throw "cargo zigbuild failed" }
        } finally {
            Pop-Location
        }
    }
}

if (-not $DryRun -and -not (Test-Path $RelayBin)) {
    throw "Missing cross-compiled binary: $RelayBin"
}

$TokenHash = ""
if (-not $DryRun) {
    if ([string]::IsNullOrWhiteSpace($Token)) {
        $Token = [Environment]::GetEnvironmentVariable("WP_DEPLOY_TOKEN", "Process")
    }
    if ([string]::IsNullOrWhiteSpace($Token)) {
        $secure = Read-Host "Enter WP_RELAY bearer token (input hidden)" -AsSecureString
        $bstr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
        try {
            $Token = [System.Runtime.InteropServices.Marshal]::PtrToStringAuto($bstr)
        } finally {
            [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
        }
    }
    if ([string]::IsNullOrWhiteSpace($Token)) {
        throw "Bearer token is required to compute WP_RELAY_TOKEN_HASH"
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Token.Trim())
        $TokenHash = -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString("x2") })
    } finally {
        $sha.Dispose()
        $Token = $null
    }
}

$remoteTarget = "$User@$ServerHost"
if ($DryRun) {
    Write-Host "[DryRun] Target: ${remoteTarget}:$SshPort"
    Write-Host "[DryRun] Would upload $RelayBin -> /opt/wp-relay/wp-relay (chmod 755)"
    Write-Host "[DryRun] Would upload $ServiceTemplate -> /etc/systemd/system/wp-relay.service"
    Write-Host "[DryRun] Would write /etc/wp-relay/relay.env (chmod 600, WP_RELAY_LISTEN=$RelayListen)"
    Write-Host "[DryRun] Would create /var/lib/wp-relay (chmod 700) and restart wp-relay.service"
    exit 0
}

Write-Host "Uploading wp-relay binary and systemd unit to ${remoteTarget}..."
& scp -P $SshPort $RelayBin "${remoteTarget}:/tmp/wp-relay.new"
if ($LASTEXITCODE -ne 0) { throw "scp binary failed" }
& scp -P $SshPort $ServiceTemplate "${remoteTarget}:/tmp/wp-relay.service.new"
if ($LASTEXITCODE -ne 0) { throw "scp service failed" }

$remoteCmd = @"
set -euo pipefail
sudo mkdir -p /opt/wp-relay /etc/wp-relay /var/lib/wp-relay
sudo mv /tmp/wp-relay.new /opt/wp-relay/wp-relay
sudo chmod 755 /opt/wp-relay/wp-relay
sudo chown ubuntu:ubuntu /var/lib/wp-relay
sudo chmod 700 /var/lib/wp-relay
sudo mv /tmp/wp-relay.service.new /etc/systemd/system/wp-relay.service
sudo tee /etc/wp-relay/relay.env >/dev/null <<'EOF'
WP_RELAY_LISTEN=$RelayListen
WP_RELAY_DB_PATH=/var/lib/wp-relay/relay.db
WP_RELAY_TOKEN_HASH=$TokenHash
EOF
sudo chmod 600 /etc/wp-relay/relay.env
sudo systemctl daemon-reload
sudo systemctl enable --now wp-relay.service
sudo systemctl restart wp-relay.service
sudo systemctl is-active wp-relay.service
"@

$remoteCmd | & ssh -p $SshPort $remoteTarget "bash -s"
if ($LASTEXITCODE -ne 0) { throw "Remote setup failed" }
Write-Host "Deployment complete. Verify /healthz via reverse proxy or SSH tunnel."
