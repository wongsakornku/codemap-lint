# AGENTS.md

## Project

`codemap-lint` (`v0.2.1`) is a Rust (Edition 2024) cross-layer code map and wiring linter distributed on PyPI as prebuilt native wheels via `maturin` (`bindings = "bin"`), with a thin Python shim (`python/code_map/`) so `python -m code_map` delegates to the native `codemap-lint` binary. It keeps zero Python runtime dependencies (`dependencies = []`).

- CLI & entry point: `src/main.rs`, `src/cli.rs`
- Engine: `src/engine/`
- Python shim: `python/code_map/__init__.py`, `python/code_map/__main__.py`
- Integration tests & bench: `tests/cli/`, `tests/lang_versions.rs` (`tests/fixtures/lang_versions/`), `tests/parser_invariants.rs`, `tests/language_contracts.rs`, `scripts/benchmark.py`
- Detailed CLI flags & JSON fields: `docs/cli-reference.md` (don't duplicate here; check it or `--help` when needed)

## Module Map

- `src/main.rs`: Minimal entry point delegating to `codemap_lint::cli::main()`.
- `src/cli.rs`: Argument parsing (`clap` derive) and command dispatch.
- `src/mcp.rs`: Local `stdio` MCP server (`codemap-lint mcp`) exposing CLI tools over JSON-RPC.
- `src/engine/`: Core `CodeMapEngine` (with typed `FactMode`) split into `mod.rs` (discovery/fact collection/shared helpers), `outline.rs`, `check.rs`, and `find.rs`.
- `src/languages.rs`: Canonical `LanguageId` enum with exhaustive dispatch helpers for language identification, discovery classification, outline routing, and SQL extraction.
- `src/discovery.rs`: Workspace file discovery (using exhaustive `LanguageId::from_path` dispatch in `classify_file`) and nested git repo detection.
- `src/config.rs` / `src/constants.rs` / `src/models.rs`: Configuration loading, shared constants (`VERSION`), and core data models (`DiscoveredFiles`, fully typed `LayerFacts` with no raw `Value` fields, `ProjectConfig`, `ConfidenceLevel`, and `DiagnosticSeverity`).
- `src/cache.rs`: File parse cache (`.codemap-cache/`).
- `src/parsers/`: Language and format parsers (`python`, `py_ast`, `javascript/` split into `mod.rs`/`api_calls.rs`/`clients.rs`/`env.rs`/`symbols.rs`, `js_source`, `typescript`, `oxc_ts`, `vue_sfc`, `go_lang`, `rust_lang` with `syn` AST outlining, `java_spring/` split into `mod.rs`/`config.rs`/`members.rs`/`maven.rs`/`symbols.rs`, `ts_ast` with `tree-sitter` Go/Java AST outlining, `html_templates`, `css`, `env_shell`, `sql`, `robot`, `common`).
- `src/frameworks/`: Framework adapters registered via `mod.rs` (`FrameworkAdapter` trait + `ALL_ADAPTERS`) extracting routes/wiring (`fastapi`, `flask`, `django`, `nextjs`, `node_web`, `tanstack`, `sveltekit`, `trpc`, `mcp`, `vite`, `go_web`, `rust_web`, `spring`, `custom_rules` with `default_route_rules.toml`, `common`).
- `src/compatibility.rs`: Manifest version compatibility guards (`VER001`) and silent-miss route diagnostics (`ROUTE001`).
- `src/checkers.rs`: Cross-layer wiring checks, config/env checks, and doc checks.
- `src/graph.rs` / `src/hotspots.rs` / `src/diff_scope.rs`: Call graph tracing, git change hotspots, and `--diff` scoping.
- `src/formatters.rs` / `src/sarif.rs`: Text/JSON output formatting, SARIF output formatting, and baseline TOML generation.
- `src/profile.rs`: Opt-in stage profiling (`CODEMAP_PROFILE=1`, prints timing breakdown to `stderr`).

## Shared Helpers & Constants

Reuse existing shared helpers instead of duplicating them in individual modules:

- `src/constants.rs`: Global constants (`VERSION`, file extensions, `HTTP_VERBS`, report keys).
- `src/frameworks/common.rs`: Path and route helpers (`file_name`, `posix_dirname`, `normalize_api_path`, `join_url_prefix`, `join_route_path`, `route_service_for`, `MethodSet`, `MethodRouteMatcher`, `GenericRouteMatcher`, `RouteMatcher`).
- `src/parsers/common.rs`: Outline/text/result helpers and query options (`SymbolQuery`, `cap_outline_text`, `collapse_ws`, `enclosing_fn`, `exact_text_pattern`, `sub_limit`, `cap_results`).
- `src/parsers/javascript/`: Shared JS/TS extraction option structs (`ApiScanOptions`, `JsExtractContext`) used by `extract_api_calls_*`, `extract_js_facts`, and `extract_ts_facts`.
- `src/parsers/oxc_ts.rs`: Shared `oxc_parser` AST outline and cached `OxcFileSummary` (`parse_oxc_summary`, `FileCache::shared_oxc`) for JS/TS imports, env reads, function spans, and adapter markers (falls back to `JsSource`/regex on diagnostics or `.vue`).
- `src/parsers/js_source.rs`: Shared JS/TS constants (`JS_CONTROL`, `JS_SKIP_PREFIXES`) and `JsSource` methods (`text_at`, `words_are`, `words_eq_at`) — don't write local `js_text` / `js_words` / `words_eq` wrappers.
- Use `slice.partition_point(|&v| v <= x)` directly instead of adding local `bisect_right` wrappers.

## Low-Token Workflow

- **Known symbol or error (single layer):** run `rg -n` (or `grep -rn` if `rg` is missing) scoped to a directory/file, then read only the matching line range. Note `.rgignore` keeps `research/` searchable.
- **Unfamiliar or large file:** run `codemap-lint --outline <path>` before reading full source. Add `--full` for line ranges or `--full --detail docs` for doc summaries.
- **Cross-layer routes, callers, or blast radius:** use `--find <query>` (optional repeatable `--path <dir-or-file>` scoping), `--trace <path> --direction both --depth 2`, or `--diff [REF]`. Open reported locations to confirm chains.
- **In-progress changes:** start with `git diff --stat`, then `git diff -U2 -- <path>`.
- **Keep output small:** prefer `--kind definition`, `--kind caller`, `--kind route`, or `--trace` over `--find ... --all`. Use `--limit N`, `-q`, or `jq` on `--json`, and run `--sql`, `--find`, `--trace`, and `--check` separately (`--sql` overrides the others).
- **Large repeated scans:** pass `--parse-cache DIR` in a private local directory to reuse parsed facts.

## Using Jev MCP (Optional)

If the `jev` MCP server is available, use it as a structured judgment gate — not as a substitute for `codemap-lint`, tests, or prose code review:

- **Use `jev_verify` / `jev_gate`** before closing non-trivial or multi-file tasks to verify completion claims and PR/commit summaries against real evidence (`git diff`, test logs, `codemap-lint --check` output).
- **Use `jev_decide`** for bounded choices with 2–6 alternatives, explicit priorities, and testable per-requirement checks; respect `none`, `ask_user`, and `investigate` escape hatches instead of re-calling to force a choice.
- **Use `jev_find`** only for semantic matching over short natural-language descriptions (up to 250 candidates); note returned `id` values may sanitize `/` to `_`.
- **Use `jev_review`** only as a quick risk gate (`auto | review | escalate`, `test_gap`, `blast_radius`) with full diffs including `#[cfg(test)]` hunks — it emits probabilities/scores only, never line-by-line explanations.
- **Do not use `jev`** for exact route/symbol/caller lookups (use `rg` or `codemap-lint`), deep bug diagnosis or prose reviews (inspect code directly or use a reviewer subagent), or proving correctness (run the Verification commands below).

## Verification

### Required before every commit

- Enable the tracked pre-commit hook in each clone with `git config --local core.hooksPath .githooks`. Each `git commit` runs `scripts/research_regression.py` against the staged tree and stops if the suite fails.
- Keep the four research checkouts under `../Research/codemap` or set `CODEMAP_RESEARCH_ROOT` to their parent directory. The checkout paths, upstream repositories, and pinned commits are listed in `scripts/research_regression.py`. The suite reads those commits from Git and leaves the checkouts untouched.
- Run `python3 scripts/research_regression.py` to check the working tree before staging. Check the expected JSON fields for each scenario. When fixing a confirmed regression, add a focused CLI test that reproduces it, including any case that must be rejected.

### Project checks

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets
cargo run --release -- --check
cargo run --release -- --check-docs
ruff check python scripts
uvx maturin build --release --out dist
python3 scripts/benchmark.py --runs 5 --json
```

## Invariants

- Preserve existing CLI flags, exit codes (e.g., `--check` exits `1` on findings), and JSON output structure.
- Keep `Cargo.toml` (`package.version`), `pyproject.toml` (`project.version`), and `python/code_map/__init__.py` (`__version__`) in sync.
- Do not add `[project.scripts]` to `pyproject.toml` — `maturin` `bindings = "bin"` installs the native `codemap-lint` executable directly into `.data/scripts/`.
- Keep `dependencies = []` (zero Python runtime dependencies).
- Run `cargo fmt --check`, `cargo test`, and `cargo clippy --all-targets` before finishing changes, and `scripts/benchmark.py` when editing hot parsers or matchers.
- When changing tokenization, parse caching, or `LayerFacts`, test cold, warm, edited, and corrupt `--parse-cache` entries.
- When changing language parsers or framework adapters, keep `tests/lang_versions.rs` (`tests/fixtures/lang_versions/`), `tests/parser_invariants.rs`, and `tests/language_contracts.rs` green.
- When adding a new language, add it to `LanguageId` in `src/languages.rs` and avoid `_ =>` wildcards in `LanguageId` matches so the compiler flags every dispatch site.
