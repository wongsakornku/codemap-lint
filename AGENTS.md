# AGENTS.md

## Project

`codemap-lint` is a zero-dependency, pure-Python 3.11+ cross-layer code map and wiring linter (`dependencies = []`, no Rust or native extensions). Its CLI lives in `src/code_map/cli.py`. The engine in `src/code_map/core/engine.py` combines file discovery, framework adapters, parsers, and the call graph. CLI integration tests are in `tests/test_cli.py`, performance regression tests are in `tests/test_perf_regressions.py`, and the synthetic latency benchmark is in `scripts/benchmark.py`.

## Working with the CLI

Run the checkout with `PYTHONPATH=src python -m code_map`.

- For a known endpoint, use `--trace <path> --direction both --depth 2` to follow local client callers and server handlers. Go tracing follows named handlers and calls on statically known receiver types. Open the reported source locations to confirm the chain. Use `--find <path>` when you need route and caller matches.
- `--trace` defaults to downstream. With `--direction both --json`, `chains` holds downstream trees and `upstream_chains` holds upstream trees. Use `--trace <start> --to <symbol>` for a shortest path.
- Use `--diff [REF]` to inspect the cross-layer blast radius of git changes (changed routes, impacted callers, calls in changed files, 2-hop upstream call-graph dependents with `hub: true` at `3+` external files, SQL in changed files, and wiring errors). `--diff --strict` exits `1` when `wiring_error_count > 0`.
- `scan_coverage` reports scan honesty (`complete`, `partial` with `gaps`, or `unavailable` with `reason`). `--diff` and `--doctor` always include `scan_coverage` in JSON; `--check`, `--sql`, `--find`, and `--trace` include it when `status != "complete"`. Text output appends `Coverage:` and deterministic `Next:` hints (hidden by `--check -q`).
- `--sql [filter]` inventories `.sql` files and SQL-shaped strings in Go, JavaScript, TypeScript, Python, Java, and Kotlin offline. Non-`.sql` source files are pre-filtered for SQL keywords before full lexing/AST parsing (`.sql` files are always parsed). Use `--limit N` for a short list or `--all --json` for the full inventory. The optional filter matches text, path, kind, or language. Use `-s` for case-sensitive matching. Check the source for items marked `dynamic`.
- Use `--outline <file.sql>` for DDL names and line ranges in migrations. Pass a directory (e.g. `--outline src --detail signatures` or `--detail docs`) for a repo-wide summary; `--detail` requires `--outline` and defaults to `structure`. Use `--sql transaction` to locate MySQL `START TRANSACTION` statements.
- Run SQL extraction, symbol search, and wiring checks as separate commands. With combined flags, the SQL mode takes precedence over `--find`, `--trace`, and `--check`.
- Use `--parse-cache DIR` to reuse Go and JS/TS tokens, Python wrapper signatures and HTTP call sites, and full `LayerFacts` across repeated scans. The POSIX stat fast path checks modification time, change time, size, device and inode outside the timestamp race window. Entries fall back to SHA-256 in the race window and on other platforms. Tokens for already-loaded text and Python analysis entries validate the text snapshot directly. Resolve cached Python call sites against the current project-wide wrapper signatures. Cache writes use a temp file and `os.replace` with `fsync=False`. Keep the cache in a private local directory. When changing tokenization or `LayerFacts`, test cold, warm, aged-mtime, edited and corrupt cache entries.

## Verification

```bash
PYTHONPATH=src python -m unittest discover -s tests
ruff check src tests
PYTHONPATH=src python -m code_map --check-docs
PYTHONPATH=src python scripts/benchmark.py --runs 5 --json
```

Preserve existing CLI exit codes and JSON fields when changing shared options. Keep `slots=True` on dataclasses in `src/code_map/core/models.py` and `src/code_map/core/graph.py`, keep `RouteMatcher` two-direction wildcard walks separate in `src/code_map/frameworks/common.py`, and run `scripts/benchmark.py` and `tests/test_perf_regressions.py` when modifying hot parsers or matchers. For behavior shared with `codemap-rs`, compare command output on equivalent fixtures. The SQL inventory reports `total`, `by_kind`, `by_lang`, and `items`. Result limits cap the items array while counts cover all matches.
