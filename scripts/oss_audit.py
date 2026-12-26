#!/usr/bin/env python3
"""Audit one or more local repositories with codemap-lint (stdlib only)."""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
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


def run_json_cmd(cmd: list[str]) -> tuple[dict[str, object], int, float]:
    start = time.perf_counter()
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    elapsed_ms = (time.perf_counter() - start) * 1000.0
    data: dict[str, object] = {}
    if proc.stdout.strip():
        try:
            parsed = json.loads(proc.stdout)
            if isinstance(parsed, dict):
                data = parsed
        except json.JSONDecodeError:
            data = {"error": "invalid_json", "stderr": proc.stderr.strip()}
    return data, proc.returncode, round(elapsed_ms, 2)


def count_collection(data: dict[str, object], key: str) -> int:
    val = data.get(key)
    if isinstance(val, list):
        return len(val)
    if isinstance(val, dict):
        return len(val)
    return 0


def audit_repo(binary: str, repo: Path) -> dict[str, object]:
    check_data, check_rc, check_ms = run_json_cmd(
        [binary, "--root", str(repo), "--check", "--json"]
    )
    docs_data, docs_rc, docs_ms = run_json_cmd(
        [binary, "--root", str(repo), "--check-docs", "--json"]
    )
    scan_cov = check_data.get("scan_coverage")
    coverage_status = (
        scan_cov.get("status", "complete") if isinstance(scan_cov, dict) else "complete"
    )
    return {
        "repo": str(repo),
        "check_exit": check_rc,
        "check_ms": check_ms,
        "docs_exit": docs_rc,
        "docs_ms": docs_ms,
        "coverage": coverage_status,
        "unmapped_fetches": count_collection(check_data, "unmapped_fetches"),
        "method_mismatches": count_collection(check_data, "method_mismatches"),
        "missing_dom_ids": count_collection(check_data, "missing_dom_ids"),
        "missing_onclick_handlers": count_collection(check_data, "missing_onclick_handlers"),
        "doc_issues": count_collection(docs_data, "missing"),
        "agent_doc_issues": count_collection(docs_data, "agent_doc_issues"),
    }


def render_markdown(rows: list[dict[str, object]]) -> str:
    lines = [
        "## codemap-lint OSS Audit Report",
        "",
        "| Repo | Coverage | Unmapped | Method | DOM ID | Handlers | Doc Refs | Agent Docs | Time (ms) |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for r in rows:
        total_ms = round(float(r["check_ms"]) + float(r["docs_ms"]), 1)
        lines.append(
            f"| `{r['repo']}` | `{r['coverage']}` | {r['unmapped_fetches']} | "
            f"{r['method_mismatches']} | {r['missing_dom_ids']} | "
            f"{r['missing_onclick_handlers']} | {r['doc_issues']} | "
            f"{r['agent_doc_issues']} | {total_ms} |"
        )
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", default=None, help="Path to codemap-lint binary")
    parser.add_argument("--repos", nargs="*", default=[], help="Local repository paths")
    parser.add_argument(
        "--repos-file",
        type=Path,
        default=None,
        help="Optional newline-delimited list of repository paths",
    )
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    parser.add_argument("--out", type=Path, default=None, help="Write report to file")
    args = parser.parse_args()

    repo_paths: list[Path] = [Path(p) for p in args.repos]
    if args.repos_file is not None:
        for line in args.repos_file.read_text(encoding="utf-8").splitlines():
            stripped = line.strip()
            if stripped and not stripped.startswith("#"):
                repo_paths.append(Path(stripped))

    if not repo_paths:
        parser.error("Provide at least one repository via --repos or --repos-file")

    binary = detect_binary(args.bin)
    rows = [audit_repo(binary, p) for p in repo_paths]
    output = json.dumps(rows, indent=2) if args.json else render_markdown(rows)

    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(output + "\n", encoding="utf-8")
    else:
        print(output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
