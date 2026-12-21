# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.1.4] - 2026-12-21

### Changed

- Renamed the binary from `kovax-mcp` to `servo-mcp`.
- Allowed `http://` (and `https://`) for loopback and private LAN addresses (`localhost`, `*.localhost`, `*.local`, `127.0.0.0/8`, `::1`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`) by default (`allow_local_http = true`), while keeping public hosts HTTPS-only (`allow_http = false`) and link-local/metadata/reserved ranges (`169.254.0.0/16`, `fe80::/10`, `0.0.0.0/8`, `::`, `255.255.255.255`, `100.64.0.0/10`) blocked (`block_private_networks = true`).
- Configured Servo TLS to explicitly verify against the system-installed root CA store (`network_use_webpki_roots = false`).
- Releases now ship a fully static Linux `x86_64` musl binary (`servo-mcp-1.1.4-linux-x86_64-musl`), smoke-tested on Ubuntu 20.04.

### Added

- Policy environment overrides: `KOVAX_ALLOW_LOCAL_HTTP`, `KOVAX_ALLOW_HTTP`, `KOVAX_BLOCK_PRIVATE_NETWORKS`.
- Optional extra PEM CA bundle config: `[tls] certificate_path` / `KOVAX_CERTIFICATE_PATH`.
- `Dockerfile.musl` and `scripts/rustc-host-dynamic.sh` for fully static Alpine 3.23 / musl builds.
- Hermes Agent MCP setup instructions in `README.md` and Ubuntu Server 20.04 runtime requirements in `docs/deployment.md`.

## [1.1.3] - 2026-12-17

### Added

- `scripts/install.sh` and `scripts/install.ps1`: one command downloads the latest Release, checks SHA-256, and prints MCP client JSON. The README quick start is that command. `docs/running.md` lists the three supported machines, the `mcpServers` clients, and the other launch paths.
- **Nine new MCP tools** closing the browser-automation gaps flagged by directory reviews:
  - `back` / `forward` — step through session history (final URL re-checked by policy).
  - `reload` — reload the current page.
  - `scroll` — scroll up / down / left / right / top / bottom, optional pixel amount.
  - `hover` — dispatch mouseover / mouseenter / mousemove on a ref (menus, tooltips).
  - `select_option` — choose a `<select>` option by value or visible text; fires input + change.
  - `press_key` — synthetic keydown / keyup on the focused element or a ref.
  - `new_tab` / `close_tab` — open a policy-checked tab (becomes active) or close one.
- `BrowserRuntime::new_tab` / `BrowserRuntime::close_tab` keep the active-tab pointer consistent.
- `ServoBackend::post_nav_check` — shared post-load policy check for navigate / back / forward / reload.
- Tool annotation tests for all nine new tools (`tests/tool_annotations.rs`).

### Fixed

- A panic inside a Servo command is logged and no longer kills the only Servo thread. Servo still cannot be started a second time in the process. `status` reports `ready: false` once that thread has exited. `Shutdown` leaves the thread and does not tear the engine down.

### Known limitations

- `press_key` dispatches synthetic events: JS handlers fire, but native form submission and default browser actions do not.
- `forward` with no forward history waits for the load budget before returning (no JS API to probe it).
- `back` pre-checks `history.length > 1` and returns an error when there is nothing to go back to.

## [1.1.2] - 2026-12-17

### Changed

- Embedded Servo is 0.9.0 (was 0.1.4). Crate default features stay off, so the browser remains one process: no `multiprocess` and no `devtools`. Enabled features are `baked-in-resources`, `clipboard`, `js_jit`, `aws-lc-rs`, and `harfrust`. Windows also enables `no-wgl`.
- Playwright medians were re-run on Servo 0.9.0 (Windows, 17 Dec 2026) for example.com, Hacker News, rust-lang.org, and the Rust article on Wikipedia. The table is in the README.

## [1.1.1] - 2026-12-16

Agent-only offscreen Servo. One binary per platform.

### Removed

- Optional visible OS window: `KOVAX_SHOW_WINDOW`, Cargo feature `window`, and `winit`. Use the MCP `screenshot` tool for PNGs.

## [1.1.0] - 2026-12-15

Servo-only single-agent release with multi-platform binaries, optional visible window, and safer download guidance for Windows.

### Added

- `KOVAX_SHOW_WINDOW=1` — optional visible Servo window (`winit` + `WindowRenderingContext`); default stays offscreen.
- Windows release/artifact packs ship mozangle `libEGL.dll` / `libGLESv2.dll` next to the exe (`servo/no-wgl`).
- CI **Artifacts** + **Release** builds for Linux x86_64, Windows MSVC, and macOS aarch64.
- `scripts/download-ci-build.sh` / `download-ci-build.ps1` and release download helpers.
- `examples/local-dev.toml` — permissive policy for local Vite (`allow_http` + loopback).
- `benchmarks/servo_vs_chrome.py` — controlled latency/RSS vs Playwright Chromium.
- GitHub Artifact Attestations on release assets; optional Azure Artifact Signing when configured.
- [`docs/download-and-trust.md`](docs/download-and-trust.md) — Chrome Safe Browsing / SmartScreen guidance.

### Changed

- **Breaking vs 1.0 Chrome-era:** Servo is the only embedded backend (single-agent). One process shares one cookie jar. Linux x86_64 remains the CI quality gate.
- Docs, landing page, SDKs, Docker, `server.json`, and launch examples describe Servo-only + window mode + CI/Release binaries.
- Prefer **GitHub Releases** (not Actions artifact CDN links) for end-user Windows downloads.
- macOS runner: `macos-15` + Homebrew `llvm@20` for `LIBCLANG_PATH`.

### Removed

- **Breaking:** Stub backend (`KOVAX_BACKEND=stub`), Chrome/CDP (`chromiumoxide`), Lightpanda tests, and multi-session MCP tools (`session_new` / `session_list` / `session_close`).
- Session isolation / `SessionBackend` / browser contexts.
- Optional `servo` cargo feature gate (Servo is a required dependency).
- Firefox backend path (exits if selected; message points at Servo).

## [1.0.1] - 2026-12-14

### Fixed

- Every MCP tool publishes boolean hints for read-only, destructive, idempotent, and open-world behavior.
- The shortest tool descriptions now say when to call the tool and what it changes.

## [1.0.0] - 2026-12-12

First stable release of the local MCP browser. The public contract is what the README security model says: policy on navigation, one Chrome process with a browser context per session, and HTTP that stays on localhost unless a bearer token is set.

### Added

- Chrome session isolation. Each session gets a browser context, and `SessionBackend` refuses tabs that belong to another session.
- HTTP transport guard. Bind defaults to `127.0.0.1`. A non-loopback bind refuses to start without `KOVAX_HTTP_TOKEN`, and `/mcp` accepts only `Authorization: Bearer`. `GET /health` is the process probe. `GET /ready` returns 503 when the shared Chrome handler has stopped.
- CI smoke for that HTTP path: a request without a token is refused, `/health` returns 200, `127.0.0.1` is blocked, and two Chrome sessions do not share cookies.
- Token benchmark and `docs/COMPARISON.md`.

### Changed

- SSRF checks resolve DNS and fail closed. Covered ranges include loopback, link-local, IPv6 ULA, IPv4-mapped IPv6, and CG-NAT. After `goto`, the final URL is checked again in `CdpBackend::navigate` and in the MCP tool; a denied redirect sends the tab to `about:blank`.
- Custom extractors run only when `evaluate_js` is enabled. Built-in extractors stay trusted.
- `KOVAX_BACKEND=firefox` exits at startup. WebDriver BiDi has no browser-context isolation, so the process does not open a shared cookie jar instead.
- Documentation is in English and matches the code. Unverified speed claims are gone.

### Still outside this release

- Redirects, clicks, and subresources are checked after the request. Pre-request blocking (`Fetch.enable`) is not implemented.
- DNS rebinding is not prevented. Chrome resolves the name again when it connects.
- Content blocking applies to the `goto` URL only.
- Firefox stays unavailable.

## [0.6.0] - 2026-12-12

### Added

- **Plugin system — custom extractors** (`src/extractor.rs`) — extract structured data from pages via JavaScript
- **7 built-in extractors** — links, forms, tables, meta, headings, images, scripts
- **Custom extractor config** (`[[extractor]]` in TOML) — define your own JS-based extractors with URL patterns
- **MCP tools** — `extract` (run extractor on page) and `extract_list` (list available extractors)
- **URL pattern matching** — glob-based URL filtering for extractors (e.g. `*.shop.com/*`)
- **ExtractorRegistry** — plugin registry with built-in + custom extractor support

## [0.5.0] - 2026-12-12

### Added

- **Firefox backend** (`src/browser/firefox.rs`) — drives real Firefox via WebDriver BiDi protocol using `thirtyfour` crate
- **Firefox config section** (`[backend.firefox]`) — configure Firefox path, headless mode, and proxy
- **Firefox backend selection** — `KOVAX_BACKEND=firefox` env var or `backend.kind = "firefox"` in config
- **Firefox backend in KovaxServer** — `with_firefox_full_config()` constructor for full-featured Firefox server

### Changed

- **BackendKind enum** — added `Firefox` variant
- **BrowserBackend trait** — now supports Firefox backend alongside CDP and Stub
- **Configuration** — added `[backend.firefox]` section to `config/default.toml`
- **Documentation** — updated README and architecture docs with Firefox backend information

## [0.4.0] - 2026-12-12

### Added

- **Landing page** (`docs-site/`) — GitHub Pages site with features, quick start, tools table, and architecture diagram
- **GitHub Pages workflow** — auto-deploy on push to `docs-site/`
- **Proxy support** — HTTP and SOCKS5 proxy via `KOVAX_PROXY` env var or `[backend.cdp] proxy` config
- **Proxy bypass** — `proxy_bypass` config for excluding hosts from proxy
- **TypeScript SDK** (`sdk/typescript/`) — npm package `kovax-sdk` with typed `KovaxClient` for all MCP tools
- **Lightpanda support** — connect to existing CDP endpoint via `KOVAX_CDP_URL` or `[backend.cdp] connect_url`

## [0.3.0] - 2026-12-12

### Added

- **Audit log** (`src/audit.rs`) — structured JSON-lines logging of every agent action (navigate, click, fill, snapshot) with timestamp, session, policy decision, and duration
- **Rate limiter** (`src/ratelimit.rs`) — token bucket per session to prevent abuse; configurable max actions/min for navigate, snapshot, click, fill
- **Content blocking** (`src/content_block.rs`) — domain-based ad/tracker blocking with built-in blocklist (40+ domains), custom block/allow lists, subdomain matching
- **Cookie persistence** (`src/cookie_store.rs`) — save/load cookies to disk per session label for login session reuse across restarts
- **Cookie MCP tools** — `get_cookies`, `set_cookies`, `clear_cookies` on `BrowserBackend` trait
- **Cookie auto-save on session close** — cookies extracted from browser and saved to disk
- **Cookie auto-load on session create** — cookies restored from disk when session label matches a saved profile
- **Proxy support** — HTTP and SOCKS5 proxy via `KOVAX_PROXY` env var or `[backend.cdp] proxy` config
- **Proxy bypass** — `proxy_bypass` config for excluding hosts from proxy
- **TypeScript SDK** (`sdk/typescript/`) — npm package with typed client for all Kovax MCP tools
- **macOS release builds** in CI
- **Auto-release workflow** — binaries attached to GitHub Releases on tag push
- Config sections: `[audit]`, `[rate_limit]`, `[content_block]`, `[cookies]` in `config/default.toml`
- Env vars: `KOVAX_AUDIT_LOG`, `KOVAX_COOKIES_DIR`, `KOVAX_PROXY`
- **Enterprise-ready**: all Phase 2 features wired into MCP tools — rate limiting, audit logging, and content blocking are active on every `goto`, `snapshot`, `click`, `fill` call

## [0.2.0] - 2026-12-11

### Added

- **CDP backend** (`src/browser/cdp.rs`) — drives real Chrome/Chromium via Chrome DevTools Protocol using `chromiumoxide` 0.9
- **`screenshot` MCP tool** — captures PNG screenshot of the current page (both stub and CDP backends)
- **Config loading** (`src/config.rs`) — loads `config/default.toml` at startup, with `KOVAX_CONFIG` env var override
- **Navigation timeout** — configurable via `policy.navigation_timeout_ms` (default 30s), prevents hangs on slow pages
- **Graceful Chrome shutdown** — `CdpBackend::drop()` signals the handler task before aborting
- **`KovaxServer::with_cdp_config()`** — accept explicit `CdpConfig` instead of defaults
- **Backend selection** via `KOVAX_BACKEND` env var (`stub` | `cdp`), CDP is now the default
- **Visual browser mode** — `KOVAX_HEADLESS=false` shows Chrome window for debugging/demos
- **Streamable HTTP transport** — `KOVAX_TRANSPORT=http` serves MCP over HTTP at `/mcp` (axum + rmcp)
- **Docker deployment** — multi-stage Dockerfile with Chromium, docker-compose.yml
- **Python SDK** — `sdk/python/` with async `KovaxClient` for all MCP tools
- **Deployment guide** — `docs/deployment.md` with stdio/HTTP/Docker instructions
- **Integration tests** — stub backend (11 tests), session store (7 tests), policy (14 tests)
- **CI** — GitHub Actions: check + test + clippy + fmt, release builds for Linux and Windows
- **Zed config example** — `examples/zed-settings.json`
- **CI download script** — `scripts/download-ci-build.sh`

### Changed

- **Default backend** switched from `stub` to `cdp` (real Chromium)
- **Default headless** — browser runs headless by default; opt-in visual mode via `KOVAX_HEADLESS=false`
- `BrowserBackend` trait now includes `screenshot()` method
- `main.rs` uses `AppConfig::load()` instead of hardcoded `PolicyConfig::default()`
- `status` tool detects actual backend kind from session instead of hardcoded "stub"
- Server instructions updated (removed "no real Chromium yet" caveat)

### Fixed

- `rust-toolchain.toml` — removed conflicting target override that broke MSVC builds
- Clippy: replaced manual `Default` impls with `#[derive(Default)]`

## [0.1.0] - 2026-12-11

### Added

- Initial scaffold: MCP stdio server via `rmcp` 3.13
- `PolicyGuard` — URL scheme validation, private network blocking, host allowlist
- `SessionStore` — multi-session with isolated backends
- `StubBackend` — in-memory fake browser for dev/tests
- MCP tools: `session_new`, `session_list`, `session_close`, `goto`, `snapshot`, `markdown`, `click`, `fill`, `tabs`, `tab_focus`, `status`
- A11y tree formatting with stable `ref` IDs
- `config/default.toml` — policy, observation, and backend configuration
- Architecture documentation