#!/usr/bin/env bash
# Download the latest Kovax release and print MCP client JSON on stdout.
#
#   curl -fsSL https://raw.githubusercontent.com/MrKamura/kovax-browser-mcp/master/scripts/install.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/MrKamura/kovax-browser-mcp/master/scripts/install.sh | bash -s -- v1.1.3
#
# Progress goes to stderr. Stdout is only the JSON.
# Linux x86_64, macOS Apple silicon, and Windows (Git Bash) are the published builds.
set -euo pipefail

REPO="${KOVAX_REPO:-MrKamura/kovax-browser-mcp}"
INSTALL_DIR="${KOVAX_INSTALL_DIR:-${HOME}/.local/servo-mcp}"
VERSION="${1:-${KOVAX_VERSION:-latest}}"

log() { printf '%s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

command -v curl >/dev/null 2>&1 || die "curl is required"

case "$(uname -s)" in
  Linux*) platform=linux ;;
  Darwin*) platform=macos ;;
  MINGW*|MSYS*|CYGWIN*) platform=windows ;;
  *) die "unsupported OS $(uname -s); published builds are Linux x86_64, macOS Apple silicon, and Windows x86_64" ;;
esac

arch="$(uname -m)"
case "$platform:$arch" in
  linux:x86_64|linux:amd64)
    if [[ "${KOVAX_LIBC:-}" == "musl" ]]; then
      asset_os=linux-x86_64-musl
    elif [[ "${KOVAX_LIBC:-}" == "gnu" ]]; then
      asset_os=linux-x86_64
    elif (ldd --version 2>&1 || true) | grep -qi musl; then
      asset_os=linux-x86_64-musl
    else
      asset_os=linux-x86_64
    fi
    ;;
  macos:arm64|macos:aarch64) asset_os=macos-aarch64 ;;
  windows:x86_64|windows:amd64) asset_os=windows-x86_64 ;;
  linux:*) die "Linux builds are x86_64 only (this machine is ${arch})" ;;
  macos:*) die "macOS builds are Apple silicon only (this machine is ${arch})" ;;
  windows:*) die "Windows builds are x86_64 only (this machine is ${arch})" ;;
esac

if [[ "$VERSION" == "latest" ]]; then
  body="$(curl -fsSL -H "Accept: application/vnd.github+json" \
    "https://api.github.com/repos/${REPO}/releases/latest")"
  tag="$(printf '%s\n' "$body" | sed -n 's/^  "tag_name": "\(v[0-9][.0-9A-Za-z-]*\)".*/\1/p' | head -n 1)"
  [[ -n "$tag" ]] || die "could not read the latest release tag from GitHub"
else
  tag="$VERSION"
  [[ "$tag" == v* ]] || tag="v${tag}"
fi
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$ ]] || die "refusing tag ${tag}"
ver="${tag#v}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

base="https://github.com/${REPO}/releases/download/${tag}"
fetch() {
  local name="$1"
  log "Downloading ${name}"
  curl -fsSL --retry 3 --retry-delay 1 -o "${tmp}/${name}" "${base}/${name}"
}

verify() {
  local file="$1" sumfile="$2" expected actual
  expected="$(awk 'NF { print $1; exit }' "$sumfile" | tr '[:upper:]' '[:lower:]')"
  [[ "$expected" =~ ^[0-9a-f]{64}$ ]] || die "checksum file for $(basename "$file") is not a SHA-256"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file" | awk '{ print $1 }' | tr '[:upper:]' '[:lower:]')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file" | awk '{ print $1 }' | tr '[:upper:]' '[:lower:]')"
  else
    die "sha256sum or shasum is required to verify the download"
  fi
  [[ "$actual" == "$expected" ]] || die "SHA-256 mismatch for $(basename "$file")"
  log "Verified SHA-256"
}

mkdir -p "$INSTALL_DIR"
command_path="${INSTALL_DIR}/servo-mcp"

if [[ "$platform" == "windows" ]]; then
  zipname="servo-mcp-${ver}-${asset_os}.zip"
  fetch "$zipname"
  if command -v unzip >/dev/null 2>&1; then
    unzip -qo "${tmp}/${zipname}" -d "$tmp"
  elif command -v python3 >/dev/null 2>&1; then
    python3 -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "${tmp}/${zipname}" "$tmp"
  elif command -v tar >/dev/null 2>&1 && tar -tf "${tmp}/${zipname}" >/dev/null 2>&1; then
    tar -xf "${tmp}/${zipname}" -C "$tmp"
  else
    die "unzip or python3 is required to unpack the Windows release"
  fi
  exe="servo-mcp-${ver}-${asset_os}.exe"
  verify "${tmp}/${exe}" "${tmp}/${exe}.sha256"
  cp -f "${tmp}/${exe}" "${INSTALL_DIR}/servo-mcp.exe"
  cp -f "${tmp}/libEGL.dll" "${tmp}/libGLESv2.dll" "$INSTALL_DIR/"
  command_path="${INSTALL_DIR}/servo-mcp.exe"
  if command -v cygpath >/dev/null 2>&1; then
    command_path="$(cygpath -m "$command_path")"
  fi
else
  bin="servo-mcp-${ver}-${asset_os}"
  fetch "$bin"
  fetch "${bin}.sha256"
  verify "${tmp}/${bin}" "${tmp}/${bin}.sha256"
  cp -f "${tmp}/${bin}" "${INSTALL_DIR}/servo-mcp"
  chmod 755 "${INSTALL_DIR}/servo-mcp"
fi

# JSON string escape for the command path.
escaped="${command_path//\\/\\\\}"
escaped="${escaped//\"/\\\"}"

json="$(cat <<EOF
{
  "mcpServers": {
    "kovax": {
      "command": "${escaped}",
      "env": {
        "KOVAX_BACKEND": "servo",
        "RUST_LOG": "info"
      }
    }
  }
}
EOF
)"

printf '%s\n' "$json" > "${INSTALL_DIR}/mcp.json"
log "Installed ${tag} to ${INSTALL_DIR}"
log "Paste the JSON below into Cursor, Claude Desktop, or another MCP client, then restart it."
log "A copy is at ${INSTALL_DIR}/mcp.json"
printf '%s\n' "$json"
