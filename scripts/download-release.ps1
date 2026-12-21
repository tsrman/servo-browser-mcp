# Download a GitHub Release asset (preferred over Actions artifacts — better for Chrome).
# Usage:
#   pwsh scripts/download-release.ps1 -Tag v1.1.3
#   pwsh scripts/download-release.ps1 -Tag v1.1.3 -InstallDir "$env:USERPROFILE\.local\servo-mcp"
# Requires: gh

param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$Repo = "MrKamura/kovax-browser-mcp",
    [string]$InstallDir = "$env:USERPROFILE\.local\servo-mcp"
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$tmp = Join-Path $env:TEMP ("kovax-rel-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    gh release download $Tag -R $Repo -p "*windows-x86_64.zip" -D $tmp
    if (-not (Get-ChildItem $tmp -File -ErrorAction SilentlyContinue)) {
        gh release download $Tag -R $Repo -p "*windows-x86_64.exe" -D $tmp
        gh release download $Tag -R $Repo -p "libEGL.dll" -D $tmp
        gh release download $Tag -R $Repo -p "libGLESv2.dll" -D $tmp
    }
    Get-ChildItem $tmp -Recurse -File | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $InstallDir $_.Name) -Force
    }
    Get-ChildItem $InstallDir -Filter "*windows*.zip" | ForEach-Object {
        Expand-Archive $_.FullName -DestinationPath $InstallDir -Force
    }
    $exe = Get-ChildItem $InstallDir -Filter "servo-mcp-*-windows-x86_64.exe" |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($exe) {
        Copy-Item $exe.FullName (Join-Path $InstallDir "servo-mcp.exe") -Force
    }
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "Installed into $InstallDir"
Get-ChildItem $InstallDir | Format-Table Name, Length
Write-Host "Verify: compare .sha256 — see docs/download-and-trust.md"
Write-Host "Rendering is offscreen; use the MCP screenshot tool for PNGs."