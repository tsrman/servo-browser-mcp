#!/usr/bin/env python3
"""Production HTTP smoke checks for servo-mcp (Servo single-agent).

- non-loopback bind without a token refuses to start
- removed backends (stub/cdp/firefox) refuse to start
- GET /health and GET /ready return 200 without a token
- POST /mcp without a bearer token is rejected
- goto http://169.254.169.254/ is rejected by policy
- goto http://8.8.8.8/ and http://example.com/ are rejected by policy
- goto http://127.0.0.1:<port>/health succeeds by default
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

PROTOCOL = "2025-03-26"


class SmokeFailure(Exception):
    pass


def fail(message: str) -> None:
    raise SmokeFailure(message)


def http_request(
    url: str,
    method: str = "GET",
    body: bytes | None = None,
    headers: dict[str, str] | None = None,
    timeout: float = 60,
) -> tuple[int, dict[str, str], str]:
    request = urllib.request.Request(url, data=body, headers=headers or {}, method=method)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            payload = response.read().decode("utf-8", errors="replace")
            header_map = {key.lower(): value for key, value in response.headers.items()}
            return response.status, header_map, payload
    except urllib.error.HTTPError as error:
        payload = error.read().decode("utf-8", errors="replace")
        header_map = {key.lower(): value for key, value in error.headers.items()}
        return error.code, header_map, payload


def parse_mcp_body(payload: str) -> dict:
    stripped = payload.strip()
    if not stripped:
        fail("empty MCP response")
    if stripped.startswith("{") or stripped.startswith("["):
        return json.loads(stripped)
    messages = []
    for line in stripped.splitlines():
        if line.startswith("data:"):
            data = line[len("data:") :].strip()
            if data and data != "[DONE]":
                messages.append(json.loads(data))
    if not messages:
        fail(f"unrecognized MCP response: {stripped[:400]}")
    return messages[-1]


def expect_exit(binary: str, env: dict[str, str], needle: str, label: str) -> None:
    completed = subprocess.run(
        [binary],
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    output = (completed.stderr or "") + (completed.stdout or "")
    if completed.returncode == 0 or needle not in output:
        fail(f"{label} did not refuse startup.\n{output}")
    print(f"ok: {label}")


class Server:
    def __init__(self, binary: str, env: dict[str, str], base: str) -> None:
        self.base = base
        self.log = tempfile.NamedTemporaryFile(prefix="kovax-smoke-", suffix=".log", delete=False)
        self.log.close()
        self.log_handle = open(self.log.name, "w", encoding="utf-8")
        self.proc = subprocess.Popen(
            [binary],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=self.log_handle,
            text=True,
        )
        self._wait_until_ready()

    def _read_log(self) -> str:
        try:
            with open(self.log.name, encoding="utf-8", errors="replace") as handle:
                return handle.read()
        except OSError:
            return ""

    def _wait_until_ready(self) -> None:
        deadline = time.time() + 90
        last_error = "server did not open /health"
        while time.time() < deadline:
            if self.proc.poll() is not None:
                self.log_handle.close()
                fail(f"server exited early ({self.proc.returncode}): {self._read_log()}")
            try:
                status, _, body = http_request(f"{self.base}/health", timeout=2)
                if status == 200 and "ok" in body:
                    return
                last_error = f"status {status} body {body!r}"
            except Exception as error:  # noqa: BLE001 - startup probe
                last_error = str(error)
            time.sleep(0.5)
        self.stop()
        fail(last_error)

    def stop(self) -> str:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.log_handle.close()
        return self._read_log()


class Mcp:
    def __init__(self, base: str, token: str) -> None:
        self.url = f"{base}/mcp"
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

    def post(self, message: dict) -> tuple[int, dict[str, str], dict | None]:
        status, headers, payload = http_request(
            self.url,
            method="POST",
            body=json.dumps(message).encode(),
            headers=self._headers(),
            timeout=90,
        )
        parsed = parse_mcp_body(payload) if payload.strip() else None
        return status, headers, parsed

    def initialize(self) -> None:
        status, headers, message = self.post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL,
                    "capabilities": {},
                    "clientInfo": {"name": "kovax-http-smoke", "version": "0"},
                },
            }
        )
        self.next_id += 1
        if status != 200 or not message or "result" not in message:
            fail(f"initialize failed: {status} {message}")
        self.session_id = headers.get("mcp-session-id")
        if not self.session_id:
            fail("initialize did not return mcp-session-id")
        note_status, _, _ = self.post(
            {"jsonrpc": "2.0", "method": "notifications/initialized"}
        )
        if note_status not in (200, 202):
            fail(f"initialized notification returned {note_status}")

    def call_tool(self, name: str, arguments: dict) -> dict:
        status, _, message = self.post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            }
        )
        self.next_id += 1
        if status != 200 or not message or "result" not in message:
            fail(f"{name} failed: {status} {message}")
        return message["result"]


def tool_text(result: dict) -> str:
    parts = []
    for block in result.get("content") or []:
        if isinstance(block, dict) and block.get("type") == "text":
            parts.append(block.get("text") or "")
    return "\n".join(parts)


def tool_json(result: dict) -> dict:
    return json.loads(tool_text(result))


def assert_tool_ok(result: dict, label: str) -> str:
    if result.get("isError"):
        fail(f"{label} returned an error: {tool_text(result)}")
    return tool_text(result)


def assert_tool_denied(result: dict, label: str, needle: str) -> None:
    text = tool_text(result)
    if not result.get("isError") or needle not in text.lower():
        fail(f"{label} was not denied ({needle!r}): {text}")


def check_http_surface(base: str, token: str) -> None:
    health, _, health_body = http_request(f"{base}/health")
    ready, _, ready_body = http_request(f"{base}/ready")
    if health != 200 or "ok" not in health_body:
        fail(f"/health returned {health} {health_body!r}")
    if ready != 200 or "ok" not in ready_body:
        fail(f"/ready returned {ready} {ready_body!r}")
    print("ok: /health and /ready")

    denied, _, denied_body = http_request(
        f"{base}/mcp",
        method="POST",
        body=b"{}",
        headers={"content-type": "application/json"},
    )
    if denied != 401:
        fail(f"unauthenticated /mcp returned {denied}: {denied_body}")
    print("ok: /mcp without a token is rejected")

    wrong, _, _ = http_request(
        f"{base}/mcp",
        method="POST",
        body=b"{}",
        headers={
            "content-type": "application/json",
            "authorization": "Bearer wrong-token",
        },
    )
    if wrong != 401:
        fail(f"wrong token returned {wrong}")
    print("ok: wrong bearer token is rejected")


def check_single_agent(mcp: Mcp, base: str) -> None:
    tabs = tool_json(mcp.call_tool("tabs", {}))["tabs"]
    if not tabs:
        fail("expected at least one tab")
    print("ok: single-agent has a tab")

    metadata = mcp.call_tool("goto", {"url": "http://169.254.169.254/"})
    assert_tool_denied(metadata, "goto 169.254.169.254", "blocked")
    print("ok: http://169.254.169.254/ is rejected")

    public_ip_http = mcp.call_tool("goto", {"url": "http://8.8.8.8/"})
    assert_tool_denied(public_ip_http, "goto http://8.8.8.8/", "http")
    print("ok: http://8.8.8.8/ is rejected")

    public_http = mcp.call_tool("goto", {"url": "http://example.com/"})
    assert_tool_denied(public_http, "goto http://example.com/", "policy denied")
    print("ok: http://example.com/ is rejected")

    local_http = mcp.call_tool("goto", {"url": f"{base}/health"})
    assert_tool_ok(local_http, f"goto {base}/health")
    print(f"ok: {base}/health is allowed")

    shot = mcp.call_tool("screenshot", {})
    if shot.get("isError"):
        fail(f"screenshot returned an error: {tool_text(shot)}")
    image_block = next(
        (
            block
            for block in (shot.get("content") or [])
            if isinstance(block, dict)
            and block.get("type") == "image"
            and block.get("mimeType") == "image/png"
        ),
        None,
    )
    if not image_block or not image_block.get("data"):
        fail(f"screenshot did not return PNG image block: {shot}")
    png_bytes = base64.b64decode(image_block["data"])
    if not png_bytes.startswith(b"\x89PNG\r\n\x1a\n"):
        fail(f"screenshot payload is not a valid PNG ({len(png_bytes)} bytes)")
    print(f"ok: screenshot returned valid PNG ({len(png_bytes)} bytes)")

    status = tool_json(mcp.call_tool("status", {}))
    if status.get("model") != "single-agent":
        fail(f"expected single-agent model, got {status}")
    if status.get("policy", {}).get("allow_local_http") is not True:
        fail(f"expected policy.allow_local_http to be true, got {status}")
    print("ok: status reports single-agent with allow_local_http=true")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()

    binary = os.path.abspath(args.binary)
    base_env = os.environ.copy()
    base_env["RUST_LOG"] = "info"

    for removed in ("stub", "cdp", "firefox"):
        expect_exit(
            binary,
            {**base_env, "KOVAX_BACKEND": removed, "KOVAX_TRANSPORT": "stdio"},
            "not supported",
            f"{removed} backend removed",
        )
    expect_exit(
        binary,
        {
            **base_env,
            "KOVAX_BACKEND": "servo",
            "KOVAX_TRANSPORT": "http",
            "KOVAX_BIND": "0.0.0.0",
            "KOVAX_PORT": str(args.port),
        },
        "KOVAX_HTTP_TOKEN",
        "non-loopback bind without a token",
    )

    token = "smoke-token"
    base = f"http://127.0.0.1:{args.port}"
    server = Server(
        binary,
        {
            **base_env,
            "KOVAX_BACKEND": "servo",
            "KOVAX_TRANSPORT": "http",
            "KOVAX_BIND": "127.0.0.1",
            "KOVAX_PORT": str(args.port),
            "KOVAX_HTTP_TOKEN": token,
            "LIBGL_ALWAYS_SOFTWARE": "1",
        },
        base,
    )
    try:
        check_http_surface(base, token)
        mcp = Mcp(base, token)
        mcp.initialize()
        check_single_agent(mcp, base)
    finally:
        stderr = server.stop()
        if stderr.strip():
            print("--- server log ---")
            print(stderr[-4000:])
    print("smoke checks passed")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except SmokeFailure as error:
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
    except Exception as error:  # noqa: BLE001 - surface the smoke failure
        print(f"FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
