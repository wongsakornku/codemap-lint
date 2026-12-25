"""Synthetic large-repo latency benchmark & optional regression threshold check."""
from __future__ import annotations

import argparse
import json
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def _resolve_binary(explicit: str) -> str:
    if explicit:
        return explicit
    release_bin = ROOT / "target" / "release" / ("codemap-lint.exe" if sys.platform == "win32" else "codemap-lint")
    if release_bin.is_file():
        return str(release_bin)
    found = shutil.which("codemap-lint")
    if found:
        return found
    raise SystemExit("codemap-lint binary not found. Pass --bin or run `cargo build --release`.")


def _populate_synthetic_repo(repo: Path, *, files_per_side: int = 150, routes_per_file: int = 10) -> None:
    (repo / "backend").mkdir(parents=True, exist_ok=True)
    (repo / "frontend").mkdir(parents=True, exist_ok=True)
    for i in range(files_per_side):
        py_lines = ["from fastapi import FastAPI", "app = FastAPI()"]
        ts_lines: list[str] = []
        for j in range(routes_per_file):
            route_path = f"/api/mod_{i}/item_{j}/{{item_id}}"
            py_lines.append(f'@app.get("{route_path}")')
            py_lines.append(f"def get_item_{i}_{j}(item_id: str):")
            py_lines.append("    return {'ok': True}")
            ts_lines.append(f"export async function fetch_{i}_{j}(id: string) {{")
            ts_lines.append(f"  return fetch(`/api/mod_{i}/item_{j}/${{id}}`);")
            ts_lines.append("}")
        (repo / "backend" / f"mod_{i}.py").write_text("\n".join(py_lines) + "\n", encoding="utf-8")
        (repo / "frontend" / f"mod_{i}.ts").write_text("\n".join(ts_lines) + "\n", encoding="utf-8")


def _run_json(binary: str, args: list[str]) -> tuple[dict, float]:
    t0 = time.perf_counter()
    proc = subprocess.run(
        [binary, *args],
        capture_output=True,
        text=True,
        check=True,
    )
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    return json.loads(proc.stdout), elapsed_ms


def main() -> int:
    ap = argparse.ArgumentParser(description="Benchmark codemap-lint on 300 synthetic files (1,500 routes/calls)")
    ap.add_argument("--bin", dest="binary", default="", help="Path to codemap-lint executable")
    ap.add_argument("--runs", type=int, default=5, help="Number of warm timing runs (default: 5)")
    ap.add_argument("--max-check-ms", type=float, default=0.0, help="Fail if warm median --check exceeds threshold (ms)")
    ap.add_argument("--json", action="store_true", dest="as_json", help="Emit JSON metrics")
    args = ap.parse_args()

    binary = _resolve_binary(args.binary)

    with tempfile.TemporaryDirectory(prefix="codemap_bench_") as tmp:
        repo = Path(tmp) / "repo"
        cache_dir = Path(tmp) / "parse-cache"
        _populate_synthetic_repo(repo)

        check_res, cold_check_ms = _run_json(binary, ["--root", str(repo), "--check", "--json"])
        # Populate parse cache once before measuring warm cached runs.
        _run_json(binary, ["--root", str(repo), "--parse-cache", str(cache_dir), "--check", "--json"])

        live_check: list[float] = []
        warm_check: list[float] = []
        warm_find: list[float] = []
        for _ in range(max(args.runs, 1)):
            _, live_ms = _run_json(binary, ["--root", str(repo), "--check", "--json"])
            live_check.append(live_ms)

            _, warm_ms = _run_json(
                binary,
                ["--root", str(repo), "--parse-cache", str(cache_dir), "--check", "--json"],
            )
            warm_check.append(warm_ms)

            _, find_ms = _run_json(binary, ["--root", str(repo), "--find", "get_item_50_5", "--json"])
            warm_find.append(find_ms)

    payload = {
        "routes": check_res["coverage"]["route_paths"],
        "requests": check_res["coverage"]["checked_requests"],
        "cold_check_ms": round(cold_check_ms, 2),
        "live_check_median_ms": round(statistics.median(live_check), 2),
        "warm_check_median_ms": round(statistics.median(warm_check), 2),
        "warm_find_median_ms": round(statistics.median(warm_find), 2),
        "find_median_ms": round(statistics.median(warm_find), 2),
    }
    if args.as_json:
        print(json.dumps(payload, indent=2))
    else:
        print(
            f"routes={payload['routes']} requests={payload['requests']} | "
            f"cold_check={payload['cold_check_ms']} ms | "
            f"live_check_median={payload['live_check_median_ms']} ms | "
            f"warm_check_median={payload['warm_check_median_ms']} ms | "
            f"warm_find_median={payload['warm_find_median_ms']} ms"
        )
    if args.max_check_ms > 0 and payload["warm_check_median_ms"] > args.max_check_ms:
        print(
            f"REGRESSION: warm_check_median_ms {payload['warm_check_median_ms']} > {args.max_check_ms}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
