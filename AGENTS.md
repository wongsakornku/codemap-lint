# AGENTS.md

## Project

`codemap-lint` is a Python 3.11+ cross-layer code map and wiring linter. Its CLI lives in `src/code_map/cli.py`. The engine in `src/code_map/core/engine.py` combines file discovery, framework adapters, parsers, and the call graph. CLI integration tests are in `tests/test_cli.py`.

## Working with the CLI

Run the checkout with `PYTHONPATH=src python -m code_map`.

- For a known endpoint, use `--trace <path> --direction both --depth 2` to follow local client callers and server handlers. Go tracing follows named handlers and calls on statically known receiver types. Open the reported source locations to confirm the chain. Use `--find <path>` when you need route and caller matches.
- `--trace` defaults to downstream. With `--direction both --json`, `chains` holds downstream trees and `upstream_chains` holds upstream trees. Use `--trace <start> --to <symbol>` for a shortest path.
- `--sql [filter]` inventories `.sql` files and SQL-shaped strings in Go, JavaScript, TypeScript, Python, Java, and Kotlin offline. Use `--limit N` for a short list or `--all --json` for the full inventory. The optional filter matches text, path, kind, or language. Use `-s` for case-sensitive matching. Check the source for items marked `dynamic`.
- Use `--outline <file.sql>` for DDL names and line ranges in migrations. Use `--sql transaction` to locate MySQL `START TRANSACTION` statements.
- Run SQL extraction, symbol search, and wiring checks as separate commands. With combined flags, the SQL mode takes precedence over `--find`, `--trace`, and `--check`.

## Verification

```bash
PYTHONPATH=src python -m unittest discover -s tests
ruff check src tests
```

Preserve existing CLI exit codes and JSON fields when changing shared options. For behavior shared with `codemap-rs`, compare command output on equivalent fixtures. The SQL inventory reports `total`, `by_kind`, `by_lang`, and `items`. Result limits cap the items array while counts cover all matches.
