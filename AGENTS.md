# AGENTS.md

## Project

`codemap-lint` is a zero-dependency, pure-Python 3.11+ cross-layer code map and wiring linter (`dependencies = []`, no Rust or native extensions).

- CLI: `src/code_map/cli.py` (run checkout with `PYTHONPATH=src python -m code_map`)
- Engine: `src/code_map/core/engine.py`
- Key tests & bench: `tests/test_cli.py`, `tests/test_perf_regressions.py`, `scripts/benchmark.py`
- Detailed CLI flags & JSON fields: `docs/cli-reference.md` (don't duplicate here; check it or `--help` when needed)

## Low-Token Workflow

- **Known symbol or error (single layer):** run `rg -n` (or `grep -rn` if `rg` is missing) scoped to a directory/file, then read only the matching line range. Note `.rgignore` keeps `research/` searchable.
- **Unfamiliar or large file:** run `--outline <path>` before reading full source. Add `--full` for line ranges or `--full --detail docs` for doc summaries.
- **Cross-layer routes, callers, or blast radius:** use `--find <query>` (optional repeatable `--path <dir-or-file>` scoping; covers CSS / inline `<style>` `#id` selectors, non-minified `.json`, and Rust `.rs`), `--trace <path> --direction both --depth 2` (Python, JS/TS, inline `<script>` / Vue, Go, Rust, and Robot), or `--diff [REF]`. Open reported locations to confirm chains.
- **In-progress changes:** start with `git diff --stat`, then `git diff -U2 -- <path>`.
- **Keep output small:** prefer `--kind definition`, `--kind caller`, `--kind route`, or `--trace` over `--find ... --all` (which pulls in docs/comments via `[unclassified]`/`[other]`). Use `--limit N`, `-q`, or `jq` on `--json`, and run `--sql`, `--find`, `--trace`, and `--check` separately (`--sql` overrides the others).
- **Large repeated scans:** pass `--parse-cache DIR` in a private local directory to reuse parsed facts.
- **Tests:** iterate on the touched test file with `-f` (fail-fast) and `-k` first (e.g., `PYTHONPATH=src python -m unittest tests/test_cli.py -f`), then run the full suite once at the end.

## Verification

If the gitignored installer scripts are present, use `./install-local.sh --python python3.15` for a checkout install or `./install-pypi.sh --python python3.15` for a PyPI install.

```bash
PYTHONPATH=src python -m unittest discover -s tests
ruff check src tests
PYTHONPATH=src python -m code_map --check-docs
PYTHONPATH=src python scripts/benchmark.py --runs 5 --json
```

## Invariants

- Preserve existing CLI exit codes and JSON fields when changing shared options.
- Keep `slots=True` on dataclasses in `src/code_map/core/models.py` and `src/code_map/core/graph.py`.
- Keep `RouteMatcher` two-direction wildcard walks separate in `src/code_map/frameworks/common.py`.
- Run `scripts/benchmark.py` and `tests/test_perf_regressions.py` when editing hot parsers or matchers.
- When changing tokenization, Python analysis caching, or `LayerFacts`, test cold, warm, aged-mtime, edited, and corrupt `--parse-cache` entries.
- For behavior shared with `codemap-rs`, compare output on equivalent fixtures.

