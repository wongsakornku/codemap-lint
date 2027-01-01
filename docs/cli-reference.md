# CLI Reference

Detailed flags, edge cases, JSON fields, installation notes, and benchmarking for `codemap-lint` — a zero-build cross-layer wiring verifier for CI and AI coding agents.

## `--outline <path>`

The default text outline groups structural signatures and wiring hooks under one header per file. It shows decorated Python routes with their callable signatures and literal `emit()` calls in the handler body. For JavaScript, TypeScript, and Vue scripts, it also shows detected requests and links direct DOM ID listeners to requests in their inline callbacks.

Go files show registered HTTP methods and paths, including resolved router prefixes. In `.templ` files, htmx requests appear as hooks such as `hx-delete -> DELETE /items/{}`.

Pass a directory for a project-wide outline. When app files exist, directory outlines omit test files. Use `--limit` or `--all` to control how many files are shown.

Use `--full`, `-v`, or `--verbose` for the detailed text outline with exact line ranges. In full text or JSON, use `--detail structure` (default), `--detail signatures` (omits constants, adds callable signatures), or `--detail docs` (adds signatures plus the first docstring or comment summary line).

Use `--budget TOKENS` to cap outline text at approximately one token per four characters, including line endings. If the requested format exceeds the budget, the outline falls back through compact (level 0), bridges only (level 1), and a list of bridge files with counts (level 2). A footer reports the estimate and selected level. The summary is cut at whole lines when needed, and very small budgets can be exceeded by the footer alone. The flag also works with `--diff` and requires text output.

The file limit applies before budget reduction. The budget footer includes the number of files omitted by that limit when space permits. Use `--all --budget TOKENS` to apply the budget to the entire outline scope.

For `.sql` files, the outline shows tables, indexes, views, triggers, and `ALTER TABLE` statements. Robot Framework suites and resources participate in directory outlines and show imports, test cases, tasks, and user keywords. Signature and docs views include keyword arguments and documentation.

```bash
codemap-lint --outline app/routes.py
codemap-lint --outline src --full --detail docs --limit 20
codemap-lint --outline --diff --budget 300
```

```text
app/routes.py:
  GET /api/orders -> get_orders()
  POST /api/orders -> create_order() [emits: order.created]
  class OrderService
  OrderService.validate(self, order)
```

Full text reports `(no symbols found)` for empty outlines and identifies when it used the JavaScript fallback. JSON identifies that fallback with `parser_fallback`. When an explicitly selected HTML or XML file has a Robot Framework output signature, the outline skips it and JSON reports `skipped` as `generated_robot_output`.

## `--find <query>` and `--trace <start>`

Traces a symbol, API route, DOM ID, config key, env var, or free-text string across backend code, JS/TS, HTML and Go templates, CSS (`#id` selectors in `dom_ids`, classes and text in text matches), non-lockfile `.json` files, `.env.example`, shell scripts, tests, and docs. The `[unclassified]` section can surface text that the parsers did not classify.

- Filter results with `--kind definition`, `--kind caller`, `--kind route`, or `--kind text`. Repeat the flag to combine sections, e.g. `codemap-lint --find '/api/users/[id]' --kind route --kind caller`. When every query is an API path and only `--kind route` is selected, the search skips caller and symbol analysis.
- Scope results to specific files or directory prefixes with repeatable `--path <PATH>`, e.g. `codemap-lint --find shot-dock --path src --path index.html`. Directory prefixes match on path boundaries (so `--path src` excludes sibling directories sharing the same prefix, like src2).
- For repeated scans of a project, pass `--parse-cache .cache/codemap-lint` to reuse Go and JS/TS tokens, Python wrapper signatures and HTTP call sites, and cached `LayerFacts`. On POSIX, token and `LayerFacts` entries check file size, modification time, change time, device and inode. Sources within the timestamp race window and sources on other platforms are verified with BLAKE3. Tokens built from text already loaded for the current scan and Python analysis entries verify that text snapshot. Cached Python call sites are resolved against the current wrapper signatures. `LayerFacts` are saved only after their initial input snapshot is checked again. Cache writes are atomic without per-file fsync overhead. The first run can take longer. Each run still discovers current files and validates cache entries against the current inputs. Keep the cache local and remove its directory to reclaim space.
- Use `--exact` for whole-word matching and `-s` / `--case-sensitive` for short or uppercase identifiers (e.g. `PORT`).
- Search for the full name of a JavaScript or TypeScript function or service method to see the API requests extracted inside it. Use `--kind definition --kind caller` to focus on connections, then search for the API path to see matching routes.
- Use `--root <subdir>` to scope searches to a single subproject inside a monorepo.
- Use `--json` for structured output (empty sections are omitted automatically to save agent tokens).
- Route results explain how the query matched the route path. JSON reports `match` as `literal` for a direct path match, `normalized` when the normalized paths agree, `template` when a route parameter or catch-all covers the query, or `text` for a text match. These labels describe the path search; the HTTP method is shown separately.
- When an API path search includes both routes and callers, each local request can show the routes that match its HTTP method and path. JSON includes these results in `route_trace`. Multiple matches are shown as candidates. The result includes a handler name and definition line where the framework adapter can resolve them.
- If text output says `(no matches in scanned files)`, use `rg -n -F -- 'query' path/to/source` to search a specific directory or a file outside Codemap's scan.

For an endpoint's call graph, run `codemap-lint --trace /api/orders --direction both --depth 2`. The upstream tree shows statically linked callers. The downstream tree follows named Go route handlers and calls on statically known receiver types, including fields whose types come from an imported local package. With `--json`, `chains` contains the downstream tree and `upstream_chains` contains the upstream tree for `both`. Choose `--direction downstream` (the default), `upstream`, or `both` for a tree. Use `--trace <start> --to <symbol>` for a single shortest path, without `--direction`.

Robot Framework keyword searches ignore case, spaces, and underscores by default. Results under the Robot section show definitions, imports, and calls with their enclosing test, task, or keyword. Traces follow local resource imports, setup and teardown calls, common BuiltIn keyword wrappers, and keywords defined by Python files imported via a local file path. A call with multiple visible definitions is listed by search and gets no guessed trace edge.

The Robot caller search limit counts source locations. A location can list multiple matching keywords, and an inherited setup or teardown lists its first owner and the number of owners as `owner_count` in JSON when more than one test or task uses it. Traces still show each statically linked owner.

```bash
codemap-lint --outline tests/checkout.robot --full --detail docs
codemap-lint --find 'Submit Order' --kind definition --kind caller
codemap-lint --trace 'Submit Order' --direction both
```

RequestsLibrary calls appear alongside other HTTP requests. Static request paths can come from literals, Robot variables, or flat string values in explicitly imported YAML variable files. A known relative or loopback destination can link to a local route. Test sessions with runtime-only origins and requests with unknown paths remain at the request location in a trace. Runtime imports, environment selection, dynamic Python keyword APIs, and custom embedded-argument patterns require runtime context. Scanning reads source files without executing suites or importing Python libraries. A resource that relies on a library or keyword imported only by its containing suite may lack a trace edge. Discovery skips Robot-generated log.html, report.html, output.xml, rerun.xml, and rerun2.xml files when it recognizes their generator signatures. For custom report filenames and screenshots, use a dedicated output directory excluded by Git or the Codemap configuration.

For Java and Kotlin, `--find` shows enclosing methods, inferred receiver types, and Reactor operators in source order. `--outline` includes operator line ranges, Kotlin data classes, and suspend functions. Search Maven artifact IDs to see direct dependencies and plugin source roots from each `pom.xml`.

Use `--kind caller` with the receiver and method name joined by a dot to find matching Java and Kotlin call sites, including calls in tests.

WebFlux routes show handler references, Accept predicates, and registration order within each file. WebClient calls appear under `webclient` with URI templates and any resolved base URL, arguments, and query keys. Spring route search and wiring checks resolve explicitly imported literal Kotlin constants. `--check` reports unresolved routes with their mapping expressions under `unresolved_routes`.

```bash
codemap-lint --find /api/orders
codemap-lint --find on_message --exact
codemap-lint --find PORT --exact -s
codemap-lint --find create_order,OrderService --all
codemap-lint --root services/orders --find OrderService --json
```

```text
# find: /api/orders
[routes]
  GET /api/orders -> app/routes.py:12 [match: literal]
  POST /api/orders -> app/routes.py:20 [match: literal]
[fetches]
  /api/orders -> static/js/orders.js:18 (in loadOrders)
  /api/orders -> static/js/orders.js:42 (in deleteOrder)
[tests]
  tests/test_orders.py:14 (3 hits)
```

## `--check`

Catches broken cross-layer contracts before they ship (exits `1` on errors).

The default text check prints one summary line for a clean scan. Failures add one line per issue, tagged with the affected bridge and the source location when available. Timing covers the check scan. With `--strict`, informational findings that affect the exit code also count as issues. Use `-q` to hide their details.

Use `--full`, `-v`, or `--verbose` for the detailed text report. Full text shows up to 40 items per informational category and reports how many were omitted. Use `--limit` to adjust the limit, `--all` to lift it, or `-q` for errors only. Error details, JSON output, and exit codes are independent of this limit. Both `--check` and `--outline` accept `--compact` for compatibility with the default.

For requests owned by another repo, declare exact signatures in `[external_api]`. The checker reports them as info after checking local routes. See the [configuration reference](configuration.md#apis-owned-by-another-repository).

- **API coverage.** Counts distinct route paths, requests and URL references matched by path, and unresolved origins. If all counts are zero, full text says `API coverage: no routes or requests detected` and JSON returns zero counts in `coverage`. A method mismatch still counts as a path match. Coverage does not affect the exit code, and `-q` hides the summary.
- **Unresolved requests.** Informational findings explain when a host or base URL could not be determined or when a wrapper argument was unavailable for route or method matching. JSON includes the explanation in `reason`.
- **Unmapped requests.** Finds URLs in fetch, Axios, HTMX, Thymeleaf, and JSP that have no matching route in a supported framework.
- **HTTP method mismatches:** `fetch('/api/orders', { method: 'DELETE' })` against a `GET`/`POST`-only route.
- **Missing event handlers:** `onclick` / `onchange` / `oninput` / `onsubmit` calling undefined JS functions.
- **Missing DOM IDs.** Checks JS/TS ID lookups (including TypeScript generic `querySelector<T>('#id')` and `querySelectorAll<T>('#id')`) and HTMX `hx-target` values that use a single ID selector.
- **Env and config contracts.** Checks `.env.example` against environment reads in Python, JS/TS (including Hono bindings), Go, and Java/Kotlin. Spring `@Value` keys are checked against `application.properties` and flattened `application.yml` keys, including a gitignored `application*.yml`. `@ConfigurationProperties` fields count as readers of those keys. Absolute fetch URLs, including `localhost`, keep their origin in the finding. TanStack Start `createFileRoute` server handlers are routes.

  Spring config checks skip commented-out `@Value` reads and include discovered `.properties` files under `src/main/resources` referenced by literal `@PropertySource("classpath:...")` paths.
- **Proxy awareness (`proxied_fetches`).** Vite `server.proxy` and `preview.proxy` and Next.js `rewrites()` downgrade matching relative fetches to info findings when the proxy prefix has no local backend routes. Local backend routes still enforce `unmapped_fetches` and `method_mismatches`.
- **Unsafe and multi-repo roots.** Every scan command, including an explicit `--root`, refuses the filesystem root, the home directory, and the users root when those paths have no `.git`, `.codemap.toml`, or `pyproject.toml`. A parent directory with two or more nested git repositories is also refused, except `--check`, which keeps the existing `SKIPPED (multi-repo root)` result. An unmarked root that exceeds 80,000 scanned files or directories stops with the same refusal. Set `CODEMAP_MAX_DISCOVER_FILES` to a positive integer to change that ceiling (`0` uses the default). `--depth` is capped at 16.
- **Scan coverage (`scan_coverage` / `Coverage:`).** The compact summary notes partial scans. Full text ends with `Coverage: complete | partial (...) | unavailable (...)` and a `Next:` command hint (omitted with `-q`). In JSON, `--diff` and `--doctor` always include `scan_coverage`, while `--check`, `--sql`, `--find`, and `--trace` include `scan_coverage` whenever the scan is `partial` or `unavailable` (oversized files skipped, parse/adapter diagnostics, unresolved routes/origins/wrappers, or dynamic SQL).
- **Opt-in contracts (`.codemap.toml`):** multi-service cross-port checks, static AST settings validation + Levenshtein-1 typo detection, and canonical helper duplicate checks.

```bash
codemap-lint --check
codemap-lint --check --full
codemap-lint --check --full -q
codemap-lint --check --json
codemap-lint --check --format sarif
codemap-lint --check-docs --format sarif
codemap-lint --check --generate-baseline .codemap-baseline.toml
codemap-lint --check --baseline .codemap-baseline.toml
```

- **Output formats (`--format`).** Accepts `text`, `json`, or `sarif`. SARIF 2.1.0 is supported with `--check` and `--check-docs` for GitHub Code Scanning and PR annotations.
- **Standalone baseline ratchet (`--baseline` / `--generate-baseline`).** Run `--generate-baseline` with `--check` to write a sorted `[baseline]` TOML file (or print to stdout when `PATH` is omitted) and exit `0`. Pass `--baseline` (TOML or JSON) in CI to suppress existing entries and fail only on newly introduced wiring issues.

## `--check-docs`

Checks backticked names, file paths, API routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md` against the codebase. Text output lists a repeated finding once with all its document locations. Use `--json` for one record per occurrence.

Name matching includes word occurrences in Dart and Robot Framework source files. Route and DOM checks use the supported framework adapters.

```bash
codemap-lint --check-docs
```

## `--sql [filter]`

Lists SQL statements in `.sql` files and SQL-shaped strings in Go, JavaScript, TypeScript, Python, Java, and Kotlin. The scan runs offline and reports file and line ranges, statement kind, and a `dynamic` hint for interpolation or concatenation. Source files without SQL signal keywords are pre-filtered before lexing or AST parsing, keeping scans fast on large polyglot repos. MySQL `START TRANSACTION` statements appear as `transaction`. Review dynamic snippets in source because the scan does not resolve runtime values or validate SQL.

```bash
codemap-lint --sql
codemap-lint --sql orders --limit 10
codemap-lint --root path/to/project --sql --all --json
```

The optional filter matches SQL text, file paths, kinds, or languages. Use `-s` for case-sensitive filtering, `--limit N` for a capped list, and `--all` for the full inventory. JSON follows the `codemap-rs --sql` inventory shape with `total`, `by_kind`, `by_lang`, and `items`, plus `truncated` when the output limit is reached. Counts describe all matches before the limit is applied.

Run `--sql`, `--find`, and `--check` in separate invocations. If combined, `--sql` takes precedence over `--find`, `--check`, and `--trace`.

## `--diff [REF]`

Maps git changes (working tree + untracked vs `HEAD`, or vs an explicit `REF` such as `HEAD~1` or `main`) onto routes, impacted API callers, outbound calls made in changed files, 2-hop upstream call-graph dependents (flagging hubs with `3+` external dependent files), SQL snippets in changed files, and scoped wiring errors.

```bash
codemap-lint --diff
codemap-lint --diff HEAD~1
codemap-lint --diff main --json
codemap-lint --diff --strict   # exits 1 when wiring_error_count > 0
codemap-lint --diff HEAD --pr-summary
```

Add `--pr-summary` to render a ready-to-post Markdown PR comment summarizing changed files, impacted routes, wiring errors, and advisory heuristics for mutating routes (`POST`, `PUT`, `PATCH`, `DELETE`) without detected auth/middleware hints. Combine with `--strict` to exit `1` when `wiring_error_count > 0`.

`--diff` always reports `scan_coverage` in JSON (`complete`, `partial`, or `unavailable` for non-git repos / invalid refs) and ends text output with `Coverage:` and `Next:` lines.

Combine `--diff` with `--outline` or `--check` to scope that command to Git changes. Without a ref, the scope includes staged, unstaged, and untracked changes. An explicit ref compares tracked files in the working tree against that ref.

- `--outline --diff` includes changed files and unchanged counterparts that share an API route, DOM ID, handler, or literal event topic. An outline path narrows the changed files used as starting points. Counterparts can still come from anywhere in the project. The output limit applies to counterparts, so every matching changed file is shown.
- `--check --diff` scans the live project and reports only issues tied to a changed file or its bridge. Former route, DOM, and handler definitions can tie an unchanged reference to a deletion. The check also includes affected references in configured docs and changed Markdown files. A `[DOC]` finding contributes to exit status 1, even when plain `--check` passes.

Both commands use compact text by default and accept `--full` for detailed text. If Git or the working tree is unavailable, they warn on stderr and exit with status 1.

```bash
codemap-lint --outline --diff
codemap-lint --outline src --diff main --full
codemap-lint --check --diff
codemap-lint --check --diff HEAD~1 --full
```

## Installation Notes

`codemap-lint` is published to PyPI as prebuilt native Rust wheels (`maturin`, `bindings = "bin"`) with zero Python runtime dependencies.

- **Run without installing:** `uvx codemap-lint --check`
- **Install via Homebrew (macOS / Linux):** `brew install wongsakornku/tap/codemap-lint` (also installs the `cmlint` short command symlink)
- **Install from PyPI:** `pip install codemap-lint`, `pipx install codemap-lint`, or `uv tool install codemap-lint`
- **Run via Python module:** `python -m code_map --check` (thin shim delegating to the native `codemap-lint` executable)
- **Built-in MCP server:** `codemap-lint mcp` / `codemap-lint mcp --lean` (stdio JSON-RPC server) — see [MCP Server Guide](mcp.md)
- **Build from a local checkout:**

```bash
cargo install --path .
# or install into a Python environment via maturin:
uv pip install .
```

> **Agent Sandbox tip:** When an AI coding agent runs inside a restricted sandbox where directories outside the active workspace aren't mounted, install non-editably (`uv pip install /path/to/codemap-lint` or `cargo install --path /path/to/codemap-lint`) so `codemap-lint` works immediately inside any project environment.

## Performance & Benchmarking

`codemap-lint` runs as a compiled native Rust binary with parallel directory discovery and parsing (`rayon`), fast-path JS/TS/Go lexers, SIMD keyword pre-filtering (`aho-corasick` / `memchr`), BLAKE3 content hashing, and an optional disk `--parse-cache`.

Set `CODEMAP_PROFILE=1` to print inclusive stage timing breakdowns to `stderr` (keeping `stdout` clean for `--json`).

Run the built-in synthetic benchmark (300 files, 1,500 routes and fetch calls):

```bash
cargo build --release
python3 scripts/benchmark.py --runs 5 --json
```
