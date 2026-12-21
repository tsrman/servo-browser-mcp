# Download the latest Kovax release and print MCP client JSON.
#
#   irm https://raw.githubusercontent.com/MrKamura/kovax-browser-mcp/master/scripts/install.ps1 | iex
#
# Pin a tag with $env:KOVAX_VERSION = "v1.1.3" before the command.
# Progress is written to the host. The pipeline output is only the JSON.
$ErrorActionPreference = "Stop"

$Repo = if ($env:KOVAX_REPO) { $env:KOVAX_REPO } else { "MrKamura/kovax-browser-mcp" }
$InstallDir = if ($env:KOVAX_INSTALL_DIR) { $env:KOVAX_INSTALL_DIR } else { Join-Path $HOME ".local\servo-mcp" }
$Version = if ($env:KOVAX_VERSION) { $env:KOVAX_VERSION } else { "latest" }

if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") {
    throw "Windows builds are x86_64 only (this machine is $env:PROCESSOR_ARCHITECTURE)"
}

function Get-KovaxTag {
    if ($Version -eq "latest") {
        $release = Invoke-RestMethod -Headers @{ Accept = "application/vnd.github+json" } `
            -Uri "https://api.github.com/repos/$Repo/releases/latest"
        $tag = $release.tag_name
        if (-not $tag) { throw "could not read the latest release tag from GitHub" }
        return $tag
    }
    if ($Version.StartsWith("v")) { return $Version }
    return "v$Version"
}

$tag = Get-KovaxTag
if ($tag -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$') {
    throw "refusing tag $tag"
}
$ver = $tag.Substring(1)

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$tmp = Join-Path $env:TEMP ("kovax-install-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

try {
    $zipName = "servo-mcp-$ver-windows-x86_64.zip"
    $zipPath = Join-Path $tmp $zipName
    Write-Host "Downloading $zipName"
    Invoke-WebRequest -Uri "https://github.com/$Repo/releases/download/$tag/$zipName" -OutFile $zipPath
    Expand-Archive -Path $zipPath -DestinationPath $tmp -Force

    $exeName = "servo-mcp-$ver-windows-x86_64.exe"
    $exePath = Join-Path $tmp $exeName
    $sumPath = Join-Path $tmp "$exeName.sha256"
    $expected = (Get-Content -Raw $sumPath).Split(" ", [System.StringSplitOptions]::RemoveEmptyEntries)[0].ToLowerInvariant()
    if ($expected -notmatch '^[0-9a-f]{64}$') { throw "checksum file for $exeName is not a SHA-256" }
    $actual = (Get-FileHash $exePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { throw "SHA-256 mismatch for $exeName" }
    Write-Host "Verified SHA-256"

    Copy-Item $exePath (Join-Path $InstallDir "servo-mcp.exe") -Force
    foreach ($dll in @("libEGL.dll", "libGLESv2.dll")) {
        Copy-Item (Join-Path $tmp $dll) (Join-Path $InstallDir $dll) -Force
    }
}
finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$command = (Join-Path $InstallDir "servo-mcp.exe") -replace '\\', '/'
$json = @"
{
  "mcpServers": {
    "kovax": {
      "command": "$command",
      "env": {
        "KOVAX_BACKEND": "servo",
        "RUST_LOG": "info"
      }
    }
  }
}
"@
[System.IO.File]::WriteAllText((Join-Path $InstallDir "mcp.json"), $json.Trim() + "`n")
Write-Host "Installed $tag to $InstallDir"
Write-Host "Paste the JSON below into Cursor, Claude Desktop, or another MCP client, then restart it."
Write-Host "A copy is at $(Join-Path $InstallDir 'mcp.json')"
Write-Output $json.Trim()
