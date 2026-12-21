"""Reproduce the Servo thread-death scenario over MCP stdio.

Drives a sequence of navigations against a servo-mcp binary and reports
whether the backend survives. Run with a fresh process each time.
"""

import json
import subprocess
import sys
import time

# Windows console defaults to cp1251 and chokes on server responses.
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.stderr.reconfigure(encoding="utf-8", errors="replace")

# Enough navigations to cross the ~30th request where the old build died.
URLS = [
    "https://example.com",
    "https://news.ycombinator.com",
    "https://www.theguardian.com",
    "https://www.ft.com",
    "https://github.com",
    "https://www.reddit.com",
    "https://dev.to",
    "https://gitlab.com",
    "https://techcrunch.com",
    "https://www.theverge.com",
    "https://www.nationalgeographic.com",
    "https://www.wikipedia.org",
    "https://developer.mozilla.org",
    "https://docs.python.org",
    "https://doc.rust-lang.org",
    "https://angular.dev",
    "https://vite.dev",
    "https://getbootstrap.com",
    "https://jquery.com",
    "https://nodejs.org",
    "https://deno.com",
    "https://bun.sh",
    "https://www.typescriptlang.org",
    "https://prettier.io",
    "https://www.bbc.com",
    "https://apnews.com",
    "https://vuejs.org",
    "https://svelte.dev",
    "https://www.amazon.com",
]


def main() -> int:
    binary = sys.argv[1] if len(sys.argv) > 1 else "servo-mcp"
    config = sys.argv[2] if len(sys.argv) > 2 else None

    proc = subprocess.Popen(
        [binary],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
    )

    def send(payload: dict) -> dict:
        proc.stdin.write(json.dumps(payload) + "\n")
        proc.stdin.flush()
        line = proc.stdout.readline()
        if not line:
            return {"error": "process closed stdout"}
        try:
            return json.loads(line)
        except json.JSONDecodeError:
            return {"error": f"non-json: {line[:200]}"}

    send(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "stress", "version": "0"},
            },
        }
    )
    proc.stdin.write(
        json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"
    )
    proc.stdin.flush()

    req_id = 10
    dead_at = None
    ok = 0
    for url in URLS:
        req_id += 1
        resp = send(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": "goto", "arguments": {"url": url}},
            }
        )
        blob = json.dumps(resp)
        if "Servo thread stopped" in blob or "Servo thread dropped response" in blob:
            print(f"DEAD  {url}", flush=True)
            if dead_at is None:
                dead_at = url
            # Once dead it stays dead; keep going to confirm.
            continue
        if "isError" in blob and "error" in blob.lower():
            print(f"ERR   {url}  {blob[:120]}", flush=True)
            continue
        ok += 1
        print(f"OK    {url}", flush=True)
        time.sleep(0.2)

    print()
    print(f"survived: {ok}/{len(URLS)}")
    print(f"first death at: {dead_at}")

    proc.terminate()
    try:
        _, stderr = proc.communicate(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        _, stderr = proc.communicate()
    if stderr and "panick" in stderr.lower():
        print("\nstderr panic lines:")
        for line in stderr.splitlines():
            if "panic" in line.lower():
                print("  " + line[:300])
    return 0


if __name__ == "__main__":
    sys.exit(main())