#!/usr/bin/env bash
# Download a GitHub Release asset (preferred for end users).
# Usage:
#   ./scripts/download-release.sh v1.1.3 [linux|linux-musl|windows|macos]
set -euo pipefail

TAG="${1:?tag required, e.g. v1.1.3}"
PLATFORM="${2:-}"
REPO="${REPO:-MrKamura/kovax-browser-mcp}"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/servo-mcp}"

if [[ -z "$PLATFORM" ]]; then
  case "$(uname -s)" in
    Linux*)
      if (ldd --version 2>&1 || true) | grep -qi musl; then
        PLATFORM=linux-musl
      else
        PLATFORM=linux
      fi
      ;;
    Darwin*) PLATFORM=macos ;;
    MINGW*|MSYS*|CYGWIN*) PLATFORM=windows ;;
    *) echo "pass platform: linux|linux-musl|windows|macos" >&2; exit 1 ;;
  esac
fi

case "$PLATFORM" in
  linux) PATTERN="*linux-x86_64" ;;
  linux-musl) PATTERN="*linux-x86_64-musl" ;;
  windows) PATTERN="*windows-x86_64.zip" ;;
  macos) PATTERN="*macos-aarch64" ;;
  *) echo "bad platform" >&2; exit 1 ;;
esac

mkdir -p "$INSTALL_DIR"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
gh release download "$TAG" -R "$REPO" -p "$PATTERN" -D "$TMP"
find "$TMP" -type f -exec cp -f {} "$INSTALL_DIR/" \;
if compgen -G "$INSTALL_DIR"/*windows*.zip > /dev/null; then
  (cd "$INSTALL_DIR" && unzip -o ./*windows*.zip)
fi
echo "Installed into $INSTALL_DIR"
ls -lah "$INSTALL_DIR"
echo "Rendering is offscreen; use the MCP screenshot tool for PNGs."
echo "Verify SHA-256 — see docs/download-and-trust.md"