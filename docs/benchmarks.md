# Reproducible Benchmarks & OSS Audit

All benchmark and audit scripts use only the Python standard library and run locally against your compiled `codemap-lint` binary.

## 1. Core Synthetic Benchmark (`scripts/benchmark.py`)

Measures end-to-end latency on a 300-file synthetic project:

```bash
cargo build --release
python3 scripts/benchmark.py --runs 5 --json
```

## 2. Positioning Benchmark (`scripts/benchmark_positioning.py`)

Runs three reproducible suites:

1. **MCP schema footprint:** compares CLI hook (0 schema tokens), lean 5-tool MCP (`mcp --lean`), and full 9-tool MCP (`mcp`).
2. **Cold-start vs. warm cache latency & peak RSS:** builds a temporary polyglot project (FastAPI, HTMX, JS, Go, and `AGENTS.md`), times cold `--check` and warm `--check --parse-cache`, and records peak RSS.
3. **Catch-rate fixture suite:** verifies deterministic detection of method mismatches, unmapped requests, missing DOM IDs, stale `AGENTS.md` paths, unlinked `AGENTS.md` / `CLAUDE.md`, and unprotected mutating routes.

```bash
python3 scripts/benchmark_positioning.py --bin target/release/codemap-lint --files 30 --markdown
python3 scripts/benchmark_positioning.py --bin target/release/codemap-lint --files 30 --json
```

## 3. Open-Source Repository Audit (`scripts/oss_audit.py`)

Runs `--check --json` and `--check-docs --json` across one or more local checkouts and aggregates findings and timings into a Markdown table or JSON report:

```bash
python3 scripts/oss_audit.py --bin target/release/codemap-lint --repos path/to/repo1 path/to/repo2
python3 scripts/oss_audit.py --bin target/release/codemap-lint --repos-file repos.txt --json --out outputs/oss-audit.json
```
