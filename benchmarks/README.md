# Kovax Token-Efficiency Benchmarks

Benchmarks backing the **"10x fewer tokens"** claim on the [landing page](../docs-site/index.html).

## Quick start

```bash
# Python benchmark (no build required)
python benchmarks/token_benchmark.py

# Rust benchmark (Linux Servo toolchain)
cargo test --test token_benchmark -- --nocapture
```

## Methodology

We compare Kovax observation formats against what a traditional browser agent would consume:

| Format | What it is | How we measure |
|--------|-----------|----------------|
| **Kovax a11y tree** | `snapshot` tool output (accessibility tree with refs) | Exact chars via `format_a11y_tree()` |
| **Kovax markdown** | `markdown` tool output | Exact chars |
| **Raw HTML** | What a naive scraper fetches | Simulated realistic article page |
| **Screenshot × N** | Base64 PNG + image tokens per screenshot | Estimated from typical page complexity |

**Token estimation:** ~4 characters per token (standard approximation for English text).

**Screenshot token cost:** ~2,000 tokens per screenshot (mid-range for Claude/GPT-4o).
A screenshot-based agent typically needs 2–4 screenshots per page (full view + scrolled sections).

## Results

*Auto-updated by CI on 2026-12-11 13:03 UTC*

| Format | Chars | Tokens | vs Kovax a11y |
|--------|------:|-------:|--------------:|
| Kovax a11y tree (snapshot) | 1,980 | 495 | 1.0x (baseline) |
| Kovax markdown | 554 | 138 | 0.3x |
| Raw HTML (naive scrape) | 9,984 | 2,496 | 5.0x |
| Screenshot × 1 (image tok) | 266,666 | 2,000 | 4.0x |
| Screenshot × 3 (workflow) | 799,998 | 6,000 | 12.1x |

### Key ratios

| Comparison | Ratio | Claim support |
|------------|------:|:-------------:|
| Kovax a11y vs Raw HTML | **5.0x** fewer tokens | ✅ |
| Kovax a11y vs Screenshot × 1 | **4.0x** fewer tokens | ✅ |
| Kovax a11y vs Screenshot × 3 (workflow) | **12.1x** fewer tokens | ✅ **10x+** |


### Ref system efficiency

Kovax uses short stable refs (`e42`) instead of bounding-box coordinates:

| Metric | Kovax refs | Coordinates (x,y,w,h) | Savings |
|--------|-----------:|----------------------:|--------:|
| Per element | ~4 chars | ~30 chars | **7.5x** |
| 24 interactive elements | 96 chars | 720 chars | |


## Why "10x" is defensible

The claim compares Kovax's **text observations** against the **total token cost of a screenshot-based agent workflow**:

1. A screenshot-based agent needs **multiple screenshots** per page (full view + scrolled sections) → 3× the image token cost.
2. Each screenshot costs **~2,000 image tokens** (Claude/GPT-4o).
3. Total: ~6,000 tokens vs Kovax's ~500 tokens → **12x fewer**.

Against raw HTML (the naive scraping approach), Kovax is **5x** more efficient — still significant, but the 10x claim is strongest against the screenshot workflow that most browser agents use.

## Servo vs Chrome (latency + RSS)

Same URL, measured goto + observation + process-tree RSS:

```bash
# Kovax only (always)
python benchmarks/servo_vs_chrome.py --binary path/to/servo-mcp --url https://example.com --runs 5

# + Chrome leg (optional)
pip install playwright
playwright install chromium
python benchmarks/servo_vs_chrome.py --binary path/to/servo-mcp --url https://example.com --runs 5
```

Chrome is Playwright Chromium (Kovax no longer embeds CDP). Results: `benchmarks/servo_vs_chrome_results.json`.

## Files

| File | Purpose |
|------|---------|
| `token_benchmark.py` | Python benchmark (runnable without Rust build) |
| `servo_vs_chrome.py` | Controlled latency/RSS: Kovax Servo vs Playwright Chromium |
| `results.json` | Exported raw data for docs/landing page |
| `../tests/token_benchmark.rs` | Rust integration test (same methodology, uses real `format_a11y_tree`) |

## Reproducing with real pages

To benchmark against real web pages instead of simulated data:

1. Start Kovax with Servo: `KOVAX_BACKEND=servo servo-mcp`
2. Navigate to a page: `goto(url="https://example.com")`
3. Get snapshot: `snapshot` → measure chars
4. Get screenshot: `screenshot` → measure base64 size
5. Compare against raw HTML fetched via `curl` or `requests`

The Python benchmark uses simulated data for reproducibility, but the methodology applies directly to real pages.