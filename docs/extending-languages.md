# Extending `codemap-lint` with New Languages & Frameworks

`codemap-lint` (`v0.2.1`) is implemented in Rust (Edition 2024) and packaged for PyPI with `maturin` (`bindings = "bin"`), keeping **zero Python runtime dependencies** (`dependencies = []`). It separates parsing from contract checking across a 3-layer pipeline:

1. **Discovery & Parsers** (`src/base/discovery.rs`, `src/parsers/`) classify files into `DiscoveredFiles` and extract outlines, SQL literals, and symbols using `FileCache`.
2. **Framework Adapters** (`src/frameworks/`) emit normalized facts into `LayerFacts` (`RouteDef`, `ApiCall`, `dom_defs`, `dom_refs`, `event_refs`, `handler_defs`, `env_reads`, `env_decls`, etc.).
3. **Checkers** (`src/analysis/checkers.rs`) validate contracts purely on `LayerFacts`, so new languages automatically inherit route-to-fetch, method mismatch, env var, and docs checks.

## Checklist for Adding a New Language

1. **Register extensions**
   - Add an extension slice constant (e.g. `JS_EXTS`, `TS_EXTS`, `JVM_EXTS`, `ROBOT_EXTS`) in [constants.rs](../src/base/constants.rs).
   - Categorize the files into `DiscoveredFiles` in [models.rs](../src/base/models.rs) and [discovery.rs](../src/base/discovery.rs).

2. **Add a parser module**
   - Create a parser module under `src/parsers/` and expose it in [src/parsers/mod.rs](../src/parsers/mod.rs), returning `OutlineItem` values and normalized facts via [cache.rs](../src/base/cache.rs) (`FileCache`).
   - If the language embeds SQL strings, add an extractor in [sql.rs](../src/parsers/sql.rs) and keep the `has_sql_signal` prefilter before full lexing/parsing.
   - If you add a reusable disk parse-cache payload, test cold, warm, edited, and corrupt entries.

3. **Wire dispatch in `CodeMapEngine` and call graph**
   - Add a variant to `LanguageId` in [src/base/languages.rs](../src/base/languages.rs) without using `_ =>` wildcards in `LanguageId` matches — the compiler will flag every dispatch site in [src/base/discovery.rs](../src/base/discovery.rs) and [src/engine/](../src/engine/) (`collect_facts`, `outline_file`, `find_inner`, and SQL extraction).
   - For framework routing, add an adapter module under `src/frameworks/` and register it in [src/frameworks/mod.rs](../src/frameworks/mod.rs) and `CodeMapEngine::collect_facts`.
   - If the language participates in `--trace`, wire its definitions and calls in [graph.rs](../src/analysis/graph.rs).

4. **Preserve scan honesty (`scan_coverage`)**
   - Report `complete` only when parsing succeeded without skipped files, diagnostics, unresolved routes/origins/wrappers, or dynamic SQL.
   - When a construct cannot be resolved statically, emit a `Diagnostic` or mark the corresponding gap so `scan_coverage` reports `partial` with `gaps`.

5. **Add integration tests**
   - Add end-to-end fixture tests in [tests/cli/](../tests/cli/) covering `--outline`, `--find`, `--trace`, `--sql`, `--check`, and `scan_coverage`.

6. **Update documentation**
   - Document supported frameworks and stack behavior in [supported-stacks.md](supported-stacks.md).

## Verification

Run the standard checks after adding a language or modifying hot parsers:

```bash
cargo test
cargo clippy --all-targets
cargo run --release -- --check
cargo run --release -- --check-docs
python3 scripts/benchmark.py --runs 5 --json
```
