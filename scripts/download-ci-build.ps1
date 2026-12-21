# Download latest successful Artifacts workflow binary (Windows).
# Usage:
#   pwsh scripts/download-ci-build.ps1
#   pwsh scripts/download-ci-build.ps1 -InstallDir "$env:USERPROFILE\.local\servo-mcp"
# Requires: gh (authenticated)

param(
    [string]$Repo = "MrKamura/kovax-browser-mcp",
    [string]$Workflow = "artifacts.yml",
    [string]$InstallDir = "$env:USERPROFILE\.local\servo-mcp",
    [string]$Artifact = "servo-mcp-windows-x86_64"
)

$ErrorActionPreference = "Stop"

Write-Host "Fetching latest successful Artifacts run..."
$runId = gh run list --repo $Repo --workflow $Workflow --status success --limit 1 --json databaseId |
    ConvertFrom-Json |
    Select-Object -ExpandProperty databaseId -First 1
if (-not $runId) {
    throw "No successful Artifacts run found."
}
Write-Host "Using run #$runId"
Write-Host "https://github.com/$Repo/actions/runs/$runId"

$tmp = Join-Path $env:TEMP ("kovax-art-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    gh run download $runId --repo $Repo -n $Artifact -D $tmp
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Get-ChildItem $tmp -Recurse -File | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $InstallDir $_.Name) -Force
    }
    $exe = Join-Path $InstallDir "servo-mcp-windows-x86_64.exe"
    $local = Join-Path $InstallDir "servo-mcp.exe"
    if (Test-Path $exe) {
        Copy-Item $exe $local -Force
    }
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Installed into $InstallDir"
Get-ChildItem $InstallDir | Format-Table Name, Length

$egl = Test-Path (Join-Path $InstallDir "libEGL.dll")
$gles = Test-Path (Join-Path $InstallDir "libGLESv2.dll")
if (-not ($egl -and $gles)) {
    Write-Warning "ANGLE DLLs missing (libEGL.dll / libGLESv2.dll). Servo will panic without them."
}

$cmd = ($local -replace '\\', '/')
Write-Host @"

Zed settings fragment:

  "kovax": {
    "command": "$cmd",
    "env": {
      "KOVAX_BACKEND": "servo",
      "KOVAX_CONFIG": "C:/Users/YOU/.local/servo-mcp/local.toml",
      "RUST_LOG": "info"
    }
  }

Copy examples/local-dev.toml to local.toml for Vite http://127.0.0.1 .
"@
