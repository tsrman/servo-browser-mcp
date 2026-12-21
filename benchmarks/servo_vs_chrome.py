#!/usr/bin/env python3
"""Controlled Servo (Kovax) vs Chrome latency + RSS on the same URL.

Kovax no longer ships a CDP backend, so Chrome is measured via Playwright
Chromium when installed. Without Playwright, only the Kovax leg runs.

Example:
  python benchmarks/servo_vs_chrome.py \\
    --binary ~/.local/servo-mcp/servo-mcp.exe \\
    --url https://example.com \\
    --runs 5

Outputs a table + benchmarks/servo_vs_chrome_results.json
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass
from pathlib import Path

PROTOCOL = "2025-03-26"
ROOT = Path(__file__).resolve().parent


@dataclass
class LegResult:
    name: str
    url: str
    runs: int
    goto_ms: list[float]
    observe_ms: list[float]
    observe_chars: list[int]
    rss_mb_after: list[float]
    notes: str = ""

    def summary(self) -> dict:
        def stats(xs: list[float]) -> dict:
            if not xs:
                return {}
            return {
                "mean": round(statistics.mean(xs), 1),
                "p50": round(statistics.median(xs), 1),
                "min": round(min(xs), 1),
                "max": round(max(xs), 1),
            }

        return {
            "name": self.name,
            "url": self.url,
            "runs": self.runs,
            "goto_ms": stats(self.goto_ms),
            "observe_ms": stats(self.observe_ms),
            "observe_chars_mean": round(statistics.mean(self.observe_chars), 0)
            if self.observe_chars
            else None,
            "rss_mb_after": stats(self.rss_mb_after),
            "notes": self.notes,
        }


def http_request(
    url: str,
    method: str = "GET",
    body: bytes | None = None,
    headers: dict[str, str] | None = None,
    timeout: float = 120,
) -> tuple[int, dict[str, str], str]:
    req = urllib.request.Request(url, data=body, headers=headers or {}, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            payload = resp.read().decode("utf-8", errors="replace")
            header_map = {k.lower(): v for k, v in resp.headers.items()}
            return resp.status, header_map, payload
    except urllib.error.HTTPError as e:
        payload = e.read().decode("utf-8", errors="replace")
        header_map = {k.lower(): v for k, v in e.headers.items()}
        return e.code, header_map, payload


def parse_mcp_body(payload: str) -> dict:
    stripped = payload.strip()
    if not stripped:
        raise RuntimeError("empty MCP response")
    if stripped.startswith("{") or stripped.startswith("["):
        return json.loads(stripped)
    messages = []
    for line in stripped.splitlines():
        if line.startswith("data:"):
            data = line[len("data:") :].strip()
            if data and data != "[DONE]":
                messages.append(json.loads(data))
    if not messages:
        raise RuntimeError(f"unrecognized MCP response: {stripped[:400]}")
    return messages[-1]


class McpClient:
    def __init__(self, base: str, token: str) -> None:
        self.url = f"{base.rstrip('/')}/mcp"
        self.token = token
        self.session_id: str | None = None
        self.next_id = 1

    def _headers(self) -> dict[str, str]:
        headers = {
            "content-type": "application/json",
            "accept": "application/json, text/event-stream",
            "authorization": f"Bearer {self.token}",
        }
        if self.session_id:
            headers["mcp-session-id"] = self.session_id
        return headers

    def post(self, message: dict) -> dict:
        status, headers, payload = http_request(
            self.url,
            method="POST",
            body=json.dumps(message).encode(),
            headers=self._headers(),
        )
        if status == 202 and message.get("method", "").startswith("notifications/"):
            return {}
        if status != 200:
            raise RuntimeError(f"MCP HTTP {status}: {payload[:400]}")
        parsed = parse_mcp_body(payload) if payload.strip() else {}
        if sid := headers.get("mcp-session-id"):
            self.session_id = sid
        if "error" in parsed:
            raise RuntimeError(f"MCP error: {parsed['error']}")
        return parsed

    def initialize(self) -> None:
        msg = self.post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL,
                    "capabilities": {},
                    "clientInfo": {"name": "servo-vs-chrome", "version": "0.1"},
                },
            }
        )
        self.next_id += 1
        if "result" not in msg:
            raise RuntimeError(f"initialize failed: {msg}")
        if not self.session_id:
            raise RuntimeError("initialize did not return mcp-session-id")
        self.post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def call_tool(self, name: str, arguments: dict) -> dict:
        msg = self.post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            }
        )
        self.next_id += 1
        if "result" not in msg:
            raise RuntimeError(f"{name} failed: {msg}")
        return msg["result"]


def tool_text(result: dict) -> str:
    parts = []
    for item in result.get("content") or []:
        if isinstance(item, dict) and item.get("type") == "text":
            parts.append(item.get("text") or "")
    return "\n".join(parts)


def process_rss_mb(pid: int) -> float:
    try:
        import psutil  # type: ignore

        return psutil.Process(pid).memory_info().rss / (1024 * 1024)
    except Exception:
        pass
    if sys.platform == "win32":
        try:
            import ctypes
            from ctypes import wintypes

            class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
                _fields_ = [
                    ("cb", wintypes.DWORD),
                    ("PageFaultCount", wintypes.DWORD),
                    ("PeakWorkingSetSize", ctypes.c_size_t),
                    ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t),
                    ("PeakPagefileUsage", ctypes.c_size_t),
                ]

            GetCurrentProcess = ctypes.windll.kernel32.OpenProcess
            GetProcessMemoryInfo = ctypes.windll.psapi.GetProcessMemoryInfo
            PROCESS_QUERY_INFORMATION = 0x0400
            PROCESS_VM_READ = 0x0010
            handle = GetCurrentProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid)
            if not handle:
                return 0.0
            counters = PROCESS_MEMORY_COUNTERS()
            counters.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS)
            ok = GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb)
            ctypes.windll.kernel32.CloseHandle(handle)
            if not ok:
                return 0.0
            return counters.WorkingSetSize / (1024 * 1024)
        except Exception:
            return 0.0
    # Linux
    try:
        with open(f"/proc/{pid}/status", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) / 1024.0
    except OSError:
        return 0.0
    return 0.0


def tree_rss_mb(root_pid: int) -> float:
    """Sum RSS for process + children (Chrome is multi-process)."""
    try:
        import psutil  # type: ignore

        root = psutil.Process(root_pid)
        total = root.memory_info().rss
        for child in root.children(recursive=True):
            try:
                total += child.memory_info().rss
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        return total / (1024 * 1024)
    except Exception:
        return process_rss_mb(root_pid)


def start_kovax(binary: str, port: int, token: str, cookies_dir: Path) -> subprocess.Popen:
    env = os.environ.copy()
    env.update(
        {
            "KOVAX_BACKEND": "servo",
            "KOVAX_TRANSPORT": "http",
            "KOVAX_BIND": "127.0.0.1",
            "KOVAX_PORT": str(port),
            "KOVAX_HTTP_TOKEN": token,
            "KOVAX_COOKIES_DIR": str(cookies_dir),
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "RUST_LOG": "warn",
        }
    )
    # Local Vite / loopback pages need a permissive policy file if present.
    local_cfg = Path.home() / ".local" / "servo-mcp" / "local.toml"
    if local_cfg.is_file():
        env["KOVAX_CONFIG"] = str(local_cfg)

    creationflags = 0
    if sys.platform == "win32":
        creationflags = subprocess.CREATE_NEW_PROCESS_GROUP  # type: ignore[attr-defined]

    # Drain logs to a file. A full stderr pipe deadlocks Servo while we wait on HTTP.
    log_path = cookies_dir / "kovax-bench.log"
    log_file = open(log_path, "w", encoding="utf-8", errors="replace")
    proc = subprocess.Popen(
        [binary],
        env=env,
        stdout=log_file,
        stderr=subprocess.STDOUT,
        creationflags=creationflags,
    )
    proc._kovax_log = log_file  # type: ignore[attr-defined]
    base = f"http://127.0.0.1:{port}"
    deadline = time.time() + 90
    while time.time() < deadline:
        if proc.poll() is not None:
            log_file.flush()
            err = log_path.read_text(encoding="utf-8", errors="replace") if log_path.is_file() else ""
            raise RuntimeError(f"kovax exited early:\n{err[-4000:]}")
        try:
            status, _, body = http_request(f"{base}/ready", timeout=2)
            if status == 200 and "ok" in body:
                return proc
        except Exception:
            time.sleep(0.4)
    proc.kill()
    raise RuntimeError("kovax /ready timeout")


def run_kovax_leg(binary: str, url: str, runs: int, port: int) -> LegResult:
    token = "bench-" + os.urandom(8).hex()
    cookies = Path(tempfile.mkdtemp(prefix="kovax-bench-cookies-"))
    proc = start_kovax(binary, port, token, cookies)
    base = f"http://127.0.0.1:{port}"
    goto_ms: list[float] = []
    observe_ms: list[float] = []
    observe_chars: list[int] = []
    rss: list[float] = []
    mcp = McpClient(base, token)

    try:
        mcp.initialize()
        for i in range(runs):
            t0 = time.perf_counter()
            goto_result = mcp.call_tool("goto", {"url": url})
            goto_ms.append((time.perf_counter() - t0) * 1000)
            if goto_result.get("isError"):
                raise RuntimeError(f"goto failed: {tool_text(goto_result)}")

            t1 = time.perf_counter()
            snap = mcp.call_tool("snapshot", {})
            observe_ms.append((time.perf_counter() - t1) * 1000)
            if snap.get("isError"):
                raise RuntimeError(f"snapshot failed: {tool_text(snap)}")
            text = tool_text(snap)
            observe_chars.append(len(text))
            rss.append(tree_rss_mb(proc.pid))
            print(
                f"  [kovax] run {i + 1}/{runs}: goto={goto_ms[-1]:.0f}ms "
                f"snapshot={observe_ms[-1]:.0f}ms rss={rss[-1]:.1f}MB"
            )
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
        log_file = getattr(proc, "_kovax_log", None)
        if log_file:
            log_file.close()

    return LegResult(
        name="kovax-servo",
        url=url,
        runs=runs,
        goto_ms=goto_ms,
        observe_ms=observe_ms,
        observe_chars=observe_chars,
        rss_mb_after=rss,
        notes="single process embed; RSS = process tree",
    )


def chrome_tree_rss_mb(ancestor_pid: int) -> float:
    """RSS of Chromium processes spawned under this benchmark, not the user's browser."""
    try:
        import psutil  # type: ignore

        root = psutil.Process(ancestor_pid)
        total = 0
        for proc in root.children(recursive=True):
            try:
                name = proc.name().lower()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue
            if "chrome" not in name and "chromium" not in name:
                continue
            try:
                total += proc.memory_info().rss
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        return total / (1024 * 1024)
    except Exception:
        return 0.0


def run_chrome_leg(url: str, runs: int) -> LegResult | None:
    try:
        from playwright.sync_api import sync_playwright
    except ImportError:
        print("  [chrome] skipped — pip install playwright && playwright install chromium")
        return None

    goto_ms: list[float] = []
    observe_ms: list[float] = []
    observe_chars: list[int] = []
    rss: list[float] = []

    with sync_playwright() as p:
        browser = p.chromium.launch(headless=True)
        context = browser.new_context()
        page = context.new_page()

        for i in range(runs):
            t0 = time.perf_counter()
            page.goto(url, wait_until="domcontentloaded", timeout=120_000)
            goto_ms.append((time.perf_counter() - t0) * 1000)

            t1 = time.perf_counter()
            # Agent observation: Playwright's AI aria snapshot (refs, no screenshots).
            text = page.aria_snapshot(mode="ai") or ""
            observe_ms.append((time.perf_counter() - t1) * 1000)
            observe_chars.append(len(text))
            rss.append(chrome_tree_rss_mb(os.getpid()))
            print(
                f"  [chrome] run {i + 1}/{runs}: goto={goto_ms[-1]:.0f}ms "
                f"a11y={observe_ms[-1]:.0f}ms rss={rss[-1]:.1f}MB"
            )

        context.close()
        browser.close()

    return LegResult(
        name="playwright-chromium",
        url=url,
        runs=runs,
        goto_ms=goto_ms,
        observe_ms=observe_ms,
        observe_chars=observe_chars,
        rss_mb_after=rss,
        notes="Playwright Chromium headless; observe = page.aria_snapshot(mode=ai)",
    )


def print_table(legs: list[LegResult]) -> None:
    print()
    print("═" * 72)
    print("  Servo (Kovax) vs Chrome — same URL")
    print("═" * 72)
    for leg in legs:
        s = leg.summary()
        print(f"\n  {s['name']}")
        print(f"    goto_ms:     {s['goto_ms']}")
        print(f"    observe_ms:  {s['observe_ms']}")
        print(f"    observe_chars_mean: {s['observe_chars_mean']}")
        print(f"    rss_mb:      {s['rss_mb_after']}")
        if s["notes"]:
            print(f"    notes:       {s['notes']}")
    if len(legs) == 2 and legs[0].goto_ms and legs[1].goto_ms:
        k, c = legs[0], legs[1]
        g = statistics.mean(c.goto_ms) / statistics.mean(k.goto_ms)
        o = statistics.mean(c.observe_ms) / max(statistics.mean(k.observe_ms), 0.001)
        r = statistics.mean(c.rss_mb_after) / max(statistics.mean(k.rss_mb_after), 0.001)
        print("\n  Ratios (Chrome / Kovax):")
        print(f"    goto latency:    {g:.2f}x")
        print(f"    observe latency: {o:.2f}x")
        print(f"    RSS:             {r:.2f}x")
    print("═" * 72)


def default_binary() -> str:
    candidates = [
        Path.home() / ".local" / "servo-mcp" / "servo-mcp.exe",
        Path.home() / ".local" / "servo-mcp" / "servo-mcp",
        ROOT.parent / "target" / "release" / "servo-mcp.exe",
        ROOT.parent / "target" / "release" / "servo-mcp",
    ]
    for path in candidates:
        if path.is_file():
            return str(path)
    return "servo-mcp"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default=default_binary(), help="path to servo-mcp")
    parser.add_argument("--url", default="https://example.com/", help="page to open")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--port", type=int, default=3911)
    parser.add_argument("--skip-chrome", action="store_true")
    parser.add_argument(
        "--out",
        default=str(ROOT / "servo_vs_chrome_results.json"),
        help="JSON results path",
    )
    args = parser.parse_args()

    if not Path(args.binary).is_file():
        print(f"binary not found: {args.binary}", file=sys.stderr)
        return 1

    print(f"URL={args.url} runs={args.runs} binary={args.binary}")
    legs: list[LegResult] = []

    print("\nKovax / Servo")
    legs.append(run_kovax_leg(args.binary, args.url, args.runs, args.port))

    if not args.skip_chrome:
        print("\nChrome / Playwright")
        chrome = run_chrome_leg(args.url, args.runs)
        if chrome:
            legs.append(chrome)

    print_table(legs)
    payload = {
        "url": args.url,
        "runs": args.runs,
        "legs": [leg.summary() for leg in legs],
        "raw": {leg.name: asdict(leg) for leg in legs},
    }
    out = Path(args.out)
    out.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"\nWrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
