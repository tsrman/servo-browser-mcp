# Deployment

The README [quick start](../README.md#quick-start) installs a Release and prints MCP JSON. Other local launch paths are in [`running.md`](running.md).

**Servo-only**, single-agent (one process = one cookie jar), always offscreen. Quality gate: **Linux x86_64**. Tagged **Releases** and the **Artifacts** workflow both publish native Linux x86_64, Windows (MSVC + ANGLE DLLs), and macOS aarch64. One binary per platform.

See [`build-from-source.md`](build-from-source.md), [`download-and-trust.md`](download-and-trust.md), and:

- Releases: [`scripts/download-release.sh`](../scripts/download-release.sh) / [`download-release.ps1`](../scripts/download-release.ps1)
- CI snapshots: [`scripts/download-ci-build.sh`](../scripts/download-ci-build.sh) / [`download-ci-build.ps1`](../scripts/download-ci-build.ps1)

## Local MCP (stdio)

Point the client at the binary (Linux build or CI artifact):

```json
{
  "mcpServers": {
    "kovax": {
      "command": "/absolute/path/to/servo-mcp",
      "env": {
        "KOVAX_BACKEND": "servo"
      }
    }
  }
}
```

Windows artifact: keep `servo-mcp.exe`, `libEGL.dll`, and `libGLESv2.dll` in the same folder. See `examples/zed-settings.json`.

One process = one cookie jar. There are no multi-session tools.

### Rendering

Servo always renders offscreen (`SoftwareRenderingContext`). Use the MCP `screenshot` tool for PNGs.

### Local Vite / HTTP

Local/loopback (`localhost`, `*.localhost`, `*.local`, `127.0.0.0/8`, `::1`) and private LAN (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`) addresses are allowed over `http://` by default (`allow_local_http = true`). Public `http://` and link-local/metadata (`169.254.0.0/16`, `fe80::/10`) remain blocked. To allow public HTTP or disable network blocking entirely, copy [`examples/local-dev.toml`](../examples/local-dev.toml) and set `KOVAX_CONFIG` (or set `KOVAX_ALLOW_LOCAL_HTTP`, `KOVAX_ALLOW_HTTP`, `KOVAX_BLOCK_PRIVATE_NETWORKS`).

## HTTP

```bash
KOVAX_TRANSPORT=http KOVAX_PORT=3000 ./servo-mcp

KOVAX_TRANSPORT=http KOVAX_BIND=0.0.0.0 KOVAX_HTTP_TOKEN=$(openssl rand -hex 32) \
  ./servo-mcp
```

- `POST /mcp` — MCP (token required when non-loopback)
- `GET /health` — process up
- `GET /ready` — Servo backend healthy

Still one agent / one browser per process.

## Docker

Published image (Linux amd64, same binary as the GitHub Release):

```bash
docker pull mrkamura/kovax-mcp:1.1.3
# or
docker pull mrkamura/kovax-mcp:latest

token=$(openssl rand -hex 32)
docker run --rm -p 3000:3000 \
  -e KOVAX_HTTP_TOKEN=$token \
  mrkamura/kovax-mcp:latest
```

Build from source on Linux (Servo system deps) with the root `Dockerfile`, or for Alpine/musl with `Dockerfile.musl`. Default backend is `servo`. `docker-compose.yml` requires `KOVAX_HTTP_TOKEN` because the container binds `0.0.0.0`.

```bash
docker build -f Dockerfile.musl -t servo-mcp:musl .
token=$(openssl rand -hex 32)
KOVAX_HTTP_TOKEN=$token docker compose up --build
```

### Ubuntu Server 20.04 runtime packages

The release binary (`servo-mcp-*-linux-x86_64-musl`) is fully statically linked with musl and has no shared library dependencies. Install only root CA certificates and basic fontconfig/fonts:

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends \
  ca-certificates fontconfig fonts-dejavu-core
```

For custom/corporate CAs, copy the `.crt` file into `/usr/local/share/ca-certificates/` and run `sudo update-ca-certificates`.

### TLS root certificates

Servo is configured with `network_use_webpki_roots = false` so TLS always validates against the system-installed root CA store (`rustls-platform-verifier` / `rustls-native-certs`). On Linux and Alpine, ensure the `ca-certificates` package is installed. `SSL_CERT_FILE` / `SSL_CERT_DIR` are respected automatically; to load an additional PEM CA bundle alongside system roots, set `KOVAX_CERTIFICATE_PATH` (or `[tls] certificate_path` in the config TOML).

## Environment variables

| Variable | Default | Description |
|----------|---------|-------------|
| `KOVAX_BACKEND` | `servo` | Must be `servo` |
| `KOVAX_TRANSPORT` | `stdio` | `stdio` or `http` |
| `KOVAX_PORT` | `3000` | HTTP port |
| `KOVAX_BIND` | `127.0.0.1` | HTTP bind |
| `KOVAX_HTTP_TOKEN` | — | Bearer token (required for non-loopback) |
| `KOVAX_CONFIG` | — | Config TOML path |
| `KOVAX_ALLOW_LOCAL_HTTP` | `true` | Allow `http://` (and `https://`) for local/private LAN and `127.0.0.0/8` |
| `KOVAX_ALLOW_HTTP` | `false` | Allow `http://` for public hosts |
| `KOVAX_BLOCK_PRIVATE_NETWORKS` | `true` | Block link-local/metadata/reserved ranges (and private/loopback when `allow_local_http = false`) |
| `KOVAX_CERTIFICATE_PATH` | — | Optional extra PEM CA bundle loaded alongside system root CAs |
| `KOVAX_COOKIES_DIR` | — | Cookie persistence directory |
| `KOVAX_COOKIE_PROFILE` | — | Single-agent cookie profile label |
| `KOVAX_AUDIT_LOG` | — | Audit log path |
| `LIBGL_ALWAYS_SOFTWARE` | — | Useful on CI / weak GPUs |
| `RUST_LOG` | `info` | Log level |

Removed: `KOVAX_BACKEND=stub` / `cdp` / `firefox`, `KOVAX_CDP_URL`, `KOVAX_PROXY`, `KOVAX_HEADLESS`, `KOVAX_SHOW_WINDOW`.

## Configuration file

```bash
KOVAX_CONFIG=/path/to/my-config.toml servo-mcp
```

See [`config/default.toml`](../config/default.toml) and [`examples/local-dev.toml`](../examples/local-dev.toml).
