#!/usr/bin/env python3
"""Reproducible positioning benchmarks for codemap-lint (stdlib only).

Measures:
1. MCP schema footprint (CLI hook vs. --lean 5-tool MCP vs. full 9-tool MCP)
2. Cold-start vs. warm --parse-cache latency and peak RSS on a synthetic polyglot repo
3. "Green Build, Broken App" deterministic catch-rate fixture suite
"""

from __future__ import annotations

import argparse
import json
import math
import os
import resource
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def detect_binary(explicit: str | None) -> str:
    if explicit:
        return explicit
    for candidate in ("target/release/codemap-lint", "target/debug/codemap-lint"):
        if Path(candidate).is_file():
            return str(Path(candidate).resolve())
    found = shutil.which("codemap-lint")
    if found:
        return found
    raise FileNotFoundError(
        "codemap-lint binary not found; pass --bin or run `cargo build --release`"
    )


def estimate_tokens(chars: int) -> int:
    return math.ceil(chars / 4)


def bench_mcp_schema(binary: str, root: Path) -> list[dict[str, object]]:
    results: list[dict[str, object]] = [
        {
            "mode": "cli_hook",
            "tool_count": 0,
            "schema_bytes": 0,
            "estimated_tokens": 0,
        }
    ]
    for mode, args in [
        ("mcp_lean", ["mcp", "--lean", "--root", str(root)]),
        ("mcp_full", ["mcp", "--root", str(root)]),
    ]:
        proc = subprocess.Popen(
            [binary, *args],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        assert proc.stdin is not None and proc.stdout is not None
        try:
            init_req = {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "benchmark-positioning", "version": "1"},
                },
            }
            proc.stdin.write(json.dumps(init_req) + "\n")
            proc.stdin.flush()
            init_resp = json.loads(proc.stdout.readline())
            if "error" in init_resp:
                raise RuntimeError(f"MCP init failed ({mode}): {init_resp}")

            proc.stdin.write(
                json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"
            )
            proc.stdin.write(
                json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
                + "\n"
            )
            proc.stdin.flush()
            list_resp = json.loads(proc.stdout.readline())
            if "error" in list_resp:
                raise RuntimeError(f"MCP tools/list failed ({mode}): {list_resp}")

            tools = list_resp["result"]["tools"]
            serialized = json.dumps(tools, separators=(",", ":"))
            byte_len = len(serialized.encode("utf-8"))
            results.append(
                {
                    "mode": mode,
                    "tool_count": len(tools),
                    "schema_bytes": byte_len,
                    "estimated_tokens": estimate_tokens(len(serialized)),
                }
            )
        finally:
            proc.stdin.close()
            proc.wait(timeout=10)
    return results


def build_polyglot_repo(root: Path, file_pairs: int) -> None:
    (root / "app" / "routes").mkdir(parents=True, exist_ok=True)
    (root / "templates").mkdir(parents=True, exist_ok=True)
    (root / "static" / "js").mkdir(parents=True, exist_ok=True)
    (root / "go_svc").mkdir(parents=True, exist_ok=True)

    (root / ".codemap.toml").write_text("[project]\n", encoding="utf-8")
    (root / "AGENTS.md").write_text(
        "# Project\nRoutes live in `app/routes/item_0.py`.\n",
        encoding="utf-8",
    )

    for i in range(file_pairs):
        (root / "app" / "routes" / f"item_{i}.py").write_text(
            "from fastapi import FastAPI\n"
            "app = FastAPI()\n\n"
            f"@app.get('/api/items/{i}')\n"
            f"def get_item_{i}():\n"
            f"    return {{'id': {i}}}\n\n"
            f"@app.post('/api/items/{i}')\n"
            f"def create_item_{i}():\n"
            f"    return {{'created': {i}}}\n",
            encoding="utf-8",
        )
        (root / "templates" / f"item_{i}.html").write_text(
            f'<div id="item-{i}">\n'
            f'  <button hx-post="/api/items/{i}" hx-target="#item-{i}">Create</button>\n'
            "</div>\n",
            encoding="utf-8",
        )
        (root / "static" / "js" / f"item_{i}.js").write_text(
            f"export function loadItem{i}() {{\n"
            f"  return fetch('/api/items/{i}');\n"
            "}\n",
            encoding="utf-8",
        )

    (root / "go_svc" / "main.go").write_text(
        'package main\n\nimport "net/http"\n\n'
        "func main() {\n"
        '    http.HandleFunc("GET /api/health", func(w http.ResponseWriter, r *http.Request) {})\n'
        "}\n",
        encoding="utf-8",
    )


def run_timed(cmd: list[str]) -> tuple[int, float, int]:
    """Run cmd and return (exit_code, elapsed_ms, peak_rss_kb)."""
    if sys.platform == "linux" and Path("/usr/bin/time").is_file():
        start = time.perf_counter()
        proc = subprocess.run(
            ["/usr/bin/time", "-f", "%M", *cmd],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        elapsed_ms = (time.perf_counter() - start) * 1000.0
        rss_kb = 0
        for line in reversed(proc.stderr.splitlines()):
            line = line.strip()
            if line.isdigit():
                rss_kb = int(line)
                break
        return proc.returncode, elapsed_ms, rss_kb

    start = time.perf_counter()
    proc = subprocess.run(
        cmd,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    elapsed_ms = (time.perf_counter() - start) * 1000.0
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    rss_kb = int(rss // 1024) if sys.platform == "darwin" else int(rss)
    return proc.returncode, elapsed_ms, rss_kb


def bench_latency(binary: str, file_pairs: int, runs: int) -> dict[str, object]:
    with tempfile.TemporaryDirectory(prefix="codemap-bench-pos-") as tmp:
        root = Path(tmp) / "repo"
        cache_dir = Path(tmp) / "cache"
        build_polyglot_repo(root, file_pairs)

        cold_times: list[float] = []
        warm_times: list[float] = []
        peak_rss_kb = 0

        for _ in range(runs):
            code, ms, rss = run_timed([binary, "--root", str(root), "--check"])
            if code != 0:
                raise RuntimeError(f"Cold check unexpectedly exited {code}")
            cold_times.append(ms)
            peak_rss_kb = max(peak_rss_kb, rss)

        # Prime parse cache, then time warm runs
        prime_code, _, prime_rss = run_timed(
            [binary, "--root", str(root), "--parse-cache", str(cache_dir), "--check"]
        )
        if prime_code != 0:
            raise RuntimeError(f"Cache-priming check exited {prime_code}")
        peak_rss_kb = max(peak_rss_kb, prime_rss)

        for _ in range(runs):
            code, ms, rss = run_timed(
                [binary, "--root", str(root), "--parse-cache", str(cache_dir), "--check"]
            )
            if code != 0:
                raise RuntimeError(f"Warm check unexpectedly exited {code}")
            warm_times.append(ms)
            peak_rss_kb = max(peak_rss_kb, rss)

        cold_times.sort()
        warm_times.sort()
        mid = len(cold_times) // 2
        return {
            "files": file_pairs * 3 + 3,
            "runs": runs,
            "cold_median_ms": round(cold_times[mid], 2),
            "warm_median_ms": round(warm_times[mid], 2),
            "peak_rss_mb": round(peak_rss_kb / 1024.0, 2),
        }


def run_git(cwd: Path, *args: str) -> None:
    env = {
        **os.environ,
        "GIT_AUTHOR_NAME": "bench",
        "GIT_AUTHOR_EMAIL": "bench@example.com",
        "GIT_COMMITTER_NAME": "bench",
        "GIT_COMMITTER_EMAIL": "bench@example.com",
    }
    subprocess.run(["git", *args], cwd=cwd, env=env, check=True, stdout=subprocess.DEVNULL)


def bench_catch_rate(binary: str) -> dict[str, object]:
    cases: list[dict[str, object]] = []

    def run_case(name: str, setup, args: list[str], expect_code: int, expect_substr: str) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap-fixture-") as tmp:
            root = Path(tmp)
            setup(root)
            proc = subprocess.run(
                [binary, "--root", str(root), *args],
                capture_output=True,
                text=True,
                check=False,
            )
            caught = proc.returncode == expect_code and expect_substr in proc.stdout
            cases.append(
                {
                    "case": name,
                    "caught": caught,
                    "exit_code": proc.returncode,
                    "expected_exit_code": expect_code,
                }
            )

    def setup_method_mismatch(root: Path) -> None:
        (root / "templates").mkdir()
        (root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n"
            "@app.post('/api/orders')\ndef create_order():\n    return {}\n",
            encoding="utf-8",
        )
        (root / "templates" / "orders.html").write_text(
            '<button hx-get="/api/orders">Order</button>\n',
            encoding="utf-8",
        )

    def setup_unmapped_fetch(root: Path) -> None:
        (root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n"
            "@app.get('/api/users')\ndef list_users():\n    return []\n",
            encoding="utf-8",
        )
        (root / "client.js").write_text(
            "export const load = () => fetch('/api/missing-route');\n",
            encoding="utf-8",
        )

    def setup_missing_dom(root: Path) -> None:
        (root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n"
            "@app.post('/api/save')\ndef save():\n    return {}\n",
            encoding="utf-8",
        )
        (root / "index.html").write_text(
            '<button hx-post="/api/save" hx-target="#gone-panel">Save</button>\n',
            encoding="utf-8",
        )

    def setup_stale_doc(root: Path) -> None:
        (root / "AGENTS.md").write_text("See `src/deleted_module.rs`.\n", encoding="utf-8")

    def setup_unlinked_agent_docs(root: Path) -> None:
        (root / "AGENTS.md").write_text("# Rules\nBe careful.\n", encoding="utf-8")
        (root / "CLAUDE.md").write_text("# Claude\nCopied rules.\n", encoding="utf-8")

    def setup_unprotected_route(root: Path) -> None:
        (root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n"
            "@app.get('/api/ping')\ndef ping():\n    return {}\n",
            encoding="utf-8",
        )
        run_git(root, "init")
        run_git(root, "add", ".")
        run_git(root, "commit", "-m", "init")
        (root / "app.py").write_text(
            "from fastapi import FastAPI\napp = FastAPI()\n"
            "@app.get('/api/ping')\ndef ping():\n    return {}\n\n"
            "@app.delete('/api/admin/wipe')\ndef wipe():\n    return {}\n",
            encoding="utf-8",
        )

    run_case("htmx_method_mismatch", setup_method_mismatch, ["--check", "--json"], 1, "method_mismatches")
    run_case("unmapped_fetch", setup_unmapped_fetch, ["--check", "--json"], 1, "unmapped_fetches")
    run_case("missing_dom_id", setup_missing_dom, ["--check", "--json"], 1, "missing_dom_ids")
    run_case("stale_agents_md_path", setup_stale_doc, ["--check-docs", "--json"], 1, "deleted_module.rs")
    run_case(
        "unlinked_agents_claude_strict",
        setup_unlinked_agent_docs,
        ["--check-docs", "--strict", "--json"],
        1,
        "unlinked_agent_docs",
    )
    run_case(
        "unprotected_mutating_route_pr_summary",
        setup_unprotected_route,
        ["--diff", "HEAD", "--pr-summary", "--json"],
        0,
        "/api/admin/wipe",
    )

    caught_count = sum(1 for c in cases if c["caught"])
    return {"caught": caught_count, "total": len(cases), "cases": cases}


def render_markdown(report: dict[str, object]) -> str:
    lines = ["## codemap-lint Positioning Benchmark Report", ""]
    lines.append("### 1. MCP Schema Footprint")
    lines.append("| Mode | Tools | Serialized Bytes | Est. Tokens (chars/4) |")
    lines.append("| --- | ---: | ---: | ---: |")
    for row in report["mcp_schema"]:  # type: ignore[union-attr]
        lines.append(
            f"| `{row['mode']}` | {row['tool_count']} | {row['schema_bytes']} | {row['estimated_tokens']} |"
        )
    lat = report["latency"]
    assert isinstance(lat, dict)
    lines.extend(
        [
            "",
            "### 2. Cold-Start vs. Warm Cache Latency & Peak RSS",
            f"- Synthetic polyglot repo: **{lat['files']} files**, **{lat['runs']} runs**",
            f"- Cold `--check` median: **{lat['cold_median_ms']} ms**",
            f"- Warm `--check --parse-cache` median: **{lat['warm_median_ms']} ms**",
            f"- Peak RSS: **{lat['peak_rss_mb']} MB**",
            "",
            "### 3. 'Green Build, Broken App' Catch Rate",
        ]
    )
    catch = report["catch_rate"]
    assert isinstance(catch, dict)
    lines.append(f"- Caught: **{catch['caught']}/{catch['total']}**")
    lines.append("")
    lines.append("| Fixture | Caught | Exit Code |")
    lines.append("| --- | --- | ---: |")
    for c in catch["cases"]:
        mark = "yes" if c["caught"] else "NO"
        lines.append(f"| `{c['case']}` | {mark} | {c['exit_code']} |")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", default=None, help="Path to codemap-lint binary")
    parser.add_argument(
        "--files",
        type=int,
        default=30,
        help="Number of route/template/js triplets for latency benchmark",
    )
    parser.add_argument("--runs", type=int, default=5, help="Number of timed runs")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    parser.add_argument("--markdown", action="store_true", help="Emit Markdown summary")
    args = parser.parse_args()

    binary = detect_binary(args.bin)
    with tempfile.TemporaryDirectory(prefix="codemap-mcp-bench-") as tmp:
        root = Path(tmp)
        (root / ".codemap.toml").write_text("[project]\n", encoding="utf-8")
        mcp_schema = bench_mcp_schema(binary, root)

    report = {
        "binary": binary,
        "mcp_schema": mcp_schema,
        "latency": bench_latency(binary, args.files, args.runs),
        "catch_rate": bench_catch_rate(binary),
    }

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_markdown(report))

    catch = report["catch_rate"]
    assert isinstance(catch, dict)
    return 0 if catch["caught"] == catch["total"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
