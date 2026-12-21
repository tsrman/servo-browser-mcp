# Other ways to run Kovax

The README [quick start](../README.md#quick-start) is one command: it downloads the latest Release, checks SHA-256, and prints MCP JSON. This page is which machines and clients that command covers, and every other way to start the same binary.

Quality gate: **Linux x86_64**. Tagged releases also publish Windows x86_64 and macOS Apple silicon. Windows packs include ANGLE DLLs. Prefer a GitHub Release over an Actions artifact link. Chrome Safe Browsing often blocks unsigned `.exe` zips from the Actions CDN. Details: [`download-and-trust.md`](download-and-trust.md).

## Where the quick start works

Two commands, three builds. The script checks the OS and CPU and exits if this machine has no published binary.

| Machine | Command | Installed file |
|---------|---------|----------------|
| Linux x86_64 | `curl … \| bash` | `~/.local/servo-mcp/servo-mcp` |
| macOS Apple silicon | `curl … \| bash` | `~/.local/servo-mcp/servo-mcp` |
| Windows x86_64 | `irm … \| iex` | `%USERPROFILE%\.local\servo-mcp\servo-mcp.exe` |

Windows also needs `libEGL.dll` and `libGLESv2.dll` in that same folder. The PowerShell installer copies them there.

`curl | bash` on Windows runs only inside Git Bash (or another Bash that reports itself as MSYS/MinGW). It installs the Windows build, not the Linux one, and prints a `C:/…` path. From WSL the same command installs the Linux binary inside the distro. A Cursor or Claude Desktop process running on Windows does not see that WSL path; use the PowerShell command for a Windows client.

These machines get an error instead of a download, because the Release has no binary for them:

- Linux on ARM
- macOS on Intel
- Windows on ARM

### Clients

The installer prints JSON, and writes the same text to `~/.local/servo-mcp/mcp.json`. The top-level key is `mcpServers`. That is the shape Cursor and Claude Desktop read. Paste it into `.cursor/mcp.json` or the client's MCP settings, then restart the client.

Zed reads `context_servers` in its own settings file, not `mcpServers`. Copy the `command` path from the printed JSON into the Zed example below. Dropping `mcp.json` into Zed does nothing.

Any other host that can start a local program and speak MCP over stdio can use the installed binary. The path is the `command` value. The file name, the wrapper key, and where that file lives belong to the host. The installer does not write those.

HTTP and Docker, below, are a different setup: the client connects to a URL instead of spawning this binary.

## Pin a version or choose a directory

```bash
curl -fsSL https://raw.githubusercontent.com/MrKamura/kovax-browser-mcp/master/scripts/install.sh | bash -s -- v1.1.3
```

```powershell
$env:KOVAX_VERSION = "v1.1.3"
$env:KOVAX_INSTALL_DIR = "$env:USERPROFILE\.local\servo-mcp"
irm https://raw.githubusercontent.com/MrKamura/kovax-browser-mcp/master/scripts/install.ps1 | iex
```

`KOVAX_INSTALL_DIR` works for the shell script too.

## Download a release yourself

```bash
./scripts/download-release.sh v1.1.3
```

```powershell
pwsh scripts/download-release.ps1 -Tag v1.1.3
```

On Windows, keep `libEGL.dll` and `libGLESv2.dll` next to the `.exe`. Verify SHA-256 against the `.sha256` file on the Release page.

Dev snapshots from CI are unsigned and may trip Chrome:

```bash
./scripts/download-ci-build.sh
```

```powershell
pwsh scripts/download-ci-build.ps1
```

## Build from source

[`build-from-source.md`](build-from-source.md). The binary is `target/release/servo-mcp`. Point the MCP client at that path instead of `~/.local/servo-mcp/servo-mcp`.

## Cursor and Claude Desktop

Both clients read `mcpServers`. Copy an example, replace `YOU` with your user name, paste it into `.cursor/mcp.json` or the client's MCP settings, then restart the client.

- Linux and macOS: [`examples/mcp.json`](../examples/mcp.json) (on macOS, use `/Users/YOU` instead of `/home/YOU`)
- Windows: [`examples/mcp-windows.json`](../examples/mcp-windows.json)

## Zed

Zed uses `context_servers`, not `mcpServers`. The examples show that shape. Set `command` to the path the installer printed (`~/.local/servo-mcp/servo-mcp`, or `servo-mcp.exe` on Windows).

- Linux: [`examples/zed-settings-linux.json`](../examples/zed-settings-linux.json)
- Windows: [`examples/zed-settings.json`](../examples/zed-settings.json)

`KOVAX_CONFIG` in those examples is optional and is for local Vite.

## Rendering

Servo always renders offscreen (`SoftwareRenderingContext`). Use the MCP `screenshot` tool when the agent needs a PNG.

## Local HTTP pages (Vite)

Local/loopback (`localhost`, `*.localhost`, `*.local`, `127.0.0.0/8`, `::1`) and private LAN (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`) addresses are allowed over `http://` by default (`allow_local_http = true`). Public `http://` and link-local/metadata (`169.254.0.0/16`, `fe80::/10`) remain blocked. To override policy, copy [`examples/local-dev.toml`](../examples/local-dev.toml) and set `KOVAX_CONFIG`, or use `KOVAX_ALLOW_LOCAL_HTTP`, `KOVAX_ALLOW_HTTP`, and `KOVAX_BLOCK_PRIVATE_NETWORKS`.

## Backend

Only **Servo** is supported (embedded engine, one cookie jar per process).

```bash
KOVAX_BACKEND=servo servo-mcp
```

Any other value refuses to start. `servo` is already the default.

## HTTP transport

For remote access (still one browser / one agent):

```bash
# Loopback, no token required
KOVAX_TRANSPORT=http KOVAX_PORT=3000 servo-mcp

# Any other bind address refuses to start unless a bearer token is set
KOVAX_TRANSPORT=http KOVAX_BIND=0.0.0.0 KOVAX_HTTP_TOKEN=$(openssl rand -hex 32) servo-mcp
```

MCP endpoint: `http://localhost:3000/mcp`

`GET /health` means the process is up. `GET /ready` returns 200 while the Servo backend is healthy. Neither route requires a token.

## Docker

Published image (Linux amd64, same binary as the GitHub Release):

```bash
docker pull mrkamura/kovax-mcp:latest
# The image binds 0.0.0.0 and refuses to start without a token.
token=$(openssl rand -hex 32)
docker run -p 3000:3000 -e KOVAX_HTTP_TOKEN=$token mrkamura/kovax-mcp:latest
```

Or build from source on Linux:

```bash
docker build -t servo-mcp .
token=$(openssl rand -hex 32)
docker run -p 3000:3000 -e KOVAX_HTTP_TOKEN=$token servo-mcp
```

Compose and the full environment table: [`deployment.md`](deployment.md).
