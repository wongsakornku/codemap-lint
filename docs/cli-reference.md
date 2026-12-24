# CLI Reference

Detailed flags, edge cases, JSON fields, installation notes, and benchmarking for `codemap-lint`.

## `--outline <path>`

Save tokens before reading large files or directories. Returns symbols and exact line ranges for Python (FastAPI/Flask route badges + constants), Next.js TS/React (`component`, `hook`, `fn`, `interface`, `type`, `route.ts` verb badges), Vue (`.vue` `<script>` blocks), Java/Kotlin/Spring Boot (`class`, `interface`, `object`, `method`, `fn`, `@RestController`, `@RequestMapping`/`@GetMapping` badges), Go (types, structs, interfaces, functions, and receiver methods), HTML and templates (script blocks, template references, multi-line opening tags, and landmark IDs, or every DOM ID with `--detail docs`), CSS (section comments, block at-rules such as `@media` and `@keyframes`, and selectors with line ranges), and JavaScript.

Pass a directory (e.g. `--outline src` or `--outline .`) for a project-wide outline (test files are skipped when app files exist, and `--limit` / `--all` control how many files are shown). Add `--detail structure` (default), `--detail signatures` (omits constants, adds callable signatures), or `--detail docs` (adds signatures plus the first docstring/comment summary line).

For `.sql` files, the outline shows tables, indexes, views, triggers, and `ALTER TABLE` statements. Robot Framework suites and resources participate in directory outlines and show imports, test cases, tasks, and user keywords. Signature and docs views include keyword arguments and documentation.

```bash
codemap-lint --outline app/routes.py
codemap-lint --outline src --detail docs --limit 20
```

```text
# app/routes.py (142 lines)
12-18   fn      get_orders      GET /api/orders
20-34   fn      create_order    POST /api/orders
36-88   class   OrderService
40-62   method  OrderService.validate
```

When no symbols are extracted, text output says `(no symbols found)`. For file extensions without a dedicated parser, the outline also identifies the JavaScript fallback. JSON identifies that fallback with `parser_fallback`. When an explicitly selected HTML or XML file has a Robot Framework output signature, the outline skips it and JSON reports `skipped` as `generated_robot_output`.

## `--find <query>` and `--trace <start>`

Traces a symbol, API route, DOM ID, config key, env var, or free-text string across backend code, JS/TS, HTML and Go templates, CSS (`#id` selectors in `dom_ids`, classes and text in text matches), non-lockfile `.json` files, `.env.example`, shell scripts, tests, and docs. The `[unclassified]` section can surface text that the parsers did not classify.

- Filter results with `--kind definition`, `--kind caller`, `--kind route`, or `--kind text`. Repeat the flag to combine sections, e.g. `codemap-lint --find '/api/users/[id]' --kind route --kind caller`. When every query is an API path and only `--kind route` is selected, the search skips caller and symbol analysis.
- Scope results to specific files or directory prefixes with repeatable `--path <PATH>`, e.g. `codemap-lint --find shot-dock --path src --path index.html`. Directory prefixes match on path boundaries (so `--path src` excludes sibling directories sharing the same prefix, like src2).
- For repeated scans of a project, pass `--parse-cache .cache/codemap-lint` to reuse Go and JS/TS tokens, Python wrapper signatures and HTTP call sites, and cached `LayerFacts`. On POSIX, token and `LayerFacts` entries check file size, modification time, change time, device and inode. Sources within the timestamp race window and sources on other platforms are verified with SHA-256. Tokens built from text already loaded for the current scan and Python analysis entries verify that text snapshot. Cached Python call sites are resolved against the current wrapper signatures. `LayerFacts` are saved only after their initial input snapshot is checked again. Cache writes are atomic without per-file fsync overhead. The first run can take longer. Each run still discovers current files and validates cache entries against the current inputs. Keep the cache local and remove its directory to reclaim space.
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
codemap-lint --outline tests/checkout.robot --detail docs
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

Text output shows up to 40 items per informational category and reports how many were omitted. Use `--limit` to adjust the limit, `--all` for details, or `-q` for errors only. Error details, JSON output, and exit codes are independent of this limit.

For requests owned by another repo, declare exact signatures in `[external_api]`. The checker reports them as info after checking local routes. See the [configuration reference](configuration.md#apis-owned-by-another-repository).

- **API coverage.** Counts distinct route paths, requests and URL references matched by path, and unresolved origins. If all counts are zero, text says `API coverage: no routes or requests detected` and JSON returns zero counts in `coverage`. A method mismatch still counts as a path match. Coverage does not affect the exit code, and `-q` hides the summary.
- **Unresolved requests.** Informational findings explain when a host or base URL could not be determined or when a wrapper argument was unavailable for route or method matching. JSON includes the explanation in `reason`.
- **Unmapped requests.** Finds URLs in fetch, Axios, HTMX, Thymeleaf, and JSP that have no matching route in a supported framework.
- **HTTP method mismatches:** `fetch('/api/orders', { method: 'DELETE' })` against a `GET`/`POST`-only route.
- **Missing event handlers:** `onclick` / `onchange` / `oninput` / `onsubmit` calling undefined JS functions.
- **Missing DOM IDs.** Checks JS/TS ID lookups (including TypeScript generic `querySelector<T>('#id')` and `querySelectorAll<T>('#id')`) and HTMX `hx-target` values that use a single ID selector.
- **Env and config contracts.** Checks `.env.example` against environment reads in Python, JS/TS (including Hono bindings), Go, and Java/Kotlin. Spring `@Value` keys are checked against `application.properties` and flattened `application.yml` keys, including a gitignored `application*.yml`. `@ConfigurationProperties` fields count as readers of those keys. Absolute fetch URLs, including `localhost`, keep their origin in the finding. TanStack Start `createFileRoute` server handlers are routes.

  Spring config checks skip commented-out `@Value` reads and include discovered `.properties` files under `src/main/resources` referenced by literal `@PropertySource("classpath:...")` paths.
- **Proxy awareness (`proxied_fetches`).** Vite `server.proxy` and `preview.proxy` and Next.js `rewrites()` downgrade matching relative fetches to info findings when the proxy prefix has no local backend routes. Local backend routes still enforce `unmapped_fetches` and `method_mismatches`.
- **Multi-repo root hint (`nested_git_repos`).** Warns when run on a parent directory containing multiple git repositories without `.git`, `.codemap.toml`, or `pyproject.toml`, advising `--root <repo>`.
- **Scan coverage honesty (`scan_coverage` / `Coverage:`).** Text output ends with `Coverage: complete | partial (...) | unavailable (...)` and a deterministic `Next:` command hint (omitted with `-q`). In JSON, `--diff` and `--doctor` always include `scan_coverage`, while `--check`, `--sql`, `--find`, and `--trace` include `scan_coverage` whenever the scan is `partial` or `unavailable` (oversized files skipped, parse/adapter diagnostics, unresolved routes/origins/wrappers, or dynamic SQL).
- **Opt-in contracts (`.codemap.toml`):** multi-service cross-port checks, static AST settings validation + Levenshtein-1 typo detection, and canonical helper duplicate checks.

```bash
codemap-lint --check
codemap-lint --check -q            # errors only (hide info findings)
codemap-lint --check --json
```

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
```

`--diff` always reports `scan_coverage` in JSON (`complete`, `partial`, or `unavailable` for non-git repos / invalid refs) and ends text output with `Coverage:` and `Next:` lines.

## Installation Notes

> **Agent Sandbox tip:** When an AI coding agent runs inside a restricted sandbox where directories outside the active workspace aren't mounted, install non-editably (`pip install /path/to/codemap-lint` or `pip install git+https://github.com/wongsakornku/codemap-lint.git`) instead of `pip install -e ...` so `codemap-lint` works immediately inside any project environment.

**Standalone `zipapp` for Node.js, Go, and Java projects:**

```bash
git clone https://github.com/wongsakornku/codemap-lint.git
mkdir -p ~/.local/bin
python3 -m zipapp codemap-lint/src -p "/usr/bin/env python3" -m "code_map.cli:run" -c -o ~/.local/bin/codemap-lint
chmod +x ~/.local/bin/codemap-lint
```

## Performance & Benchmarking

`codemap-lint` stays pure Python 3.11+ with zero external or native dependencies. It keeps scans fast using slotted dataclasses, memoized route normalization and matching, fast-path JS/TS/Go lexers, and SQL keyword pre-filtering.

Run the built-in synthetic benchmark (300 files, 1,500 routes and fetch calls):

```bash
PYTHONPATH=src python3 scripts/benchmark.py --runs 5 --json
```

Typical results are ~77–88 ms warm `--check` and ~116–126 ms cold `--check`.
