# codemap-lint

[![PyPI version](https://img.shields.io/pypi/v/codemap-lint)](https://pypi.org/project/codemap-lint/)
[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-blue)](https://www.python.org/downloads/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#why-codemap-lint-how-it-compares)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)

**Zero-dependency code navigation and wiring checks for humans and AI coding agents.**

Start with a symbol or API path. Codemap shows definitions, callers, and related requests or routes with source locations. Use those locations to follow the next step in the flow or open the relevant lines.

Runs in **~70–160 ms** using only the **Python 3.11+ standard library** (including built-in `tomllib`)—no database, required cache folder, or AST indexing daemon. Scans live across **Python (FastAPI / Flask)**, **Node.js (Express / Fastify / Hono / Vite)**, **Next.js (TS/React)**, **Vue**, **Go (Gin / Echo / Chi / Fiber / net/http)**, **Java / Kotlin (Spring Boot & WebFlux)**, and **HTML templates with HTMX**.

Compilers and import linters catch broken imports. **`codemap-lint` catches broken string bridges**—the API routes (`fetch`, Axios, HTMX, Thymeleaf, JSP ↔ FastAPI, Flask, Express/Fastify/Hono, Next.js App and Pages Routers, Go, Spring Boot & WebFlux), HTML `#id` / `hx-target` hooks, inline event handlers, env/config keys, and documentation references that AI agents silently break when editing one layer without updating the other.

```text
$ codemap-lint --check
unmapped_fetches:
  /api/orders/export -> static/js/orders.js:31
method_mismatches:
  DELETE /api/orders (allowed: GET,POST) -> static/js/orders.js:42
missing_dom_ids:
  #order-total: static/js/orders.js:58
missing_onclick_handlers:
  exportCsv: templates/orders.html:19
```

Drop it into `CLAUDE.md` or `AGENTS.md` so your coding agent verifies cross-layer wiring immediately after every edit—no build or index rebuild required.

---

## Why `codemap-lint`? (How it compares)

`codemap-lint` is designed to sit alongside—not replace—heavier AST graphs and module-boundary linters.

| Capability | **codemap-lint** | **CodeGraph** | **Aider Repo Map** | **import-linter / ArchUnit** |
| :--- | :---: | :---: | :---: | :---: |
| **Primary goal** | Catch cross-layer wiring & doc drift + fast outline | Deep AST call-graph & impact queries via MCP | Rank & summarize symbols for LLM context | Enforce module import boundaries |
| **Dependencies** | **None** (Python 3.11+ stdlib) | Standalone binary / runtime | `tree-sitter` & Python deps | Language-specific package |
| **Cache / Index required** | **No** (live scan) | Yes (local index DB + watcher) | Built per session | Generally no |
| **Typical scan speed** | **~70–160 ms** | Sub-second after initial index | Depends on repo size | Fast (single-language) |
| **Cross-layer string bridges** *(Route↔Fetch/Axios/HTMX, HTML `#id`↔JS, Env/Config)* | **Yes** | Limited (focuses on AST symbols) | No | No (imports only) |
| **Docs vs. code drift (`--check-docs`)** | **Yes** | No | No | No |
| **CI exit-code gating (`--check`)** | **Yes** | No (query tool) | No (prompt context) | Yes |

## When to use `codemap-lint`

- **Use `codemap-lint` when:** you want an instant CI check (`--check`), a doc-drift detector (`--check-docs`), or a zero-setup outline/search (`--outline`, `--find`) that catches broken string references between frontend, backend, config, and docs—and works straight from `CLAUDE.md` / `AGENTS.md` after agent edits with no build or index wait.
- **Use CodeGraph when:** your coding agent needs deep multi-hop AST call-graph traversal and impact analysis across a large codebase.
- **Use Aider Repo Map when:** you want PageRank-weighted symbol summaries injected directly into an LLM prompt.
- **Use import-linter / ArchUnit when:** you need strict architectural layering rules on same-language `import` statements.

---

## Installation

```bash
# Run directly without installing (PyPI package: codemap-lint)
uvx codemap-lint --check

# Or install into your environment (provides the `codemap-lint` CLI)
pip install codemap-lint
codemap-lint --check

# Refresh the copy installed with pipx (local checkout, or PyPI via `pipx upgrade`)
codemap-lint update

# Or run the latest main branch from GitHub
uvx --from git+https://github.com/wongsakornku/codemap-lint codemap-lint --check
```

> **Agent Sandbox tip:** When an AI coding agent runs inside a restricted sandbox where directories outside the active workspace aren't mounted, install non-editably (`pip install /path/to/codemap-lint` or `pip install git+https://github.com/wongsakornku/codemap-lint.git`) instead of `pip install -e ...` so `codemap-lint` works immediately inside any project environment.
>
> **Standalone `zipapp` for Node.js, Go, and Java projects**
> ```bash
> git clone https://github.com/wongsakornku/codemap-lint.git
> mkdir -p ~/.local/bin
> python3 -m zipapp codemap-lint/src -p "/usr/bin/env python3" -m "code_map.cli:run" -c -o ~/.local/bin/codemap-lint
> chmod +x ~/.local/bin/codemap-lint
> ```

---

## Core Modes

### 1. `--outline <path>` — Save tokens before reading large files or directories

Returns symbols and exact line ranges for Python (FastAPI/Flask route badges + constants), Next.js TS/React (`component`, `hook`, `fn`, `interface`, `type`, `route.ts` verb badges), Vue (`.vue` `<script>` blocks), Java/Kotlin/Spring Boot (`class`, `interface`, `object`, `method`, `fn`, `@RestController`, `@RequestMapping`/`@GetMapping` badges), Go (types, structs, interfaces, functions, and receiver methods), HTML and templates (script blocks, template references, and landmark IDs), and JavaScript.

Pass a directory (e.g. `--outline src` or `--outline .`) for a project-wide outline (test files are skipped when app files exist, and `--limit` / `--all` control how many files are shown). Add `--detail structure` (default), `--detail signatures` (omits constants, adds callable signatures), or `--detail docs` (adds signatures plus the first docstring/comment summary line).

For `.sql` files, the outline shows tables, indexes, views, triggers, and `ALTER TABLE` statements.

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

When no symbols are extracted, text output says `(no symbols found)`. For file extensions without a dedicated parser, the outline also identifies the JavaScript fallback. JSON identifies that fallback with `parser_fallback`.

### 2. `--find <query>` — Cross-layer trace in one command

Traces a symbol, API route, DOM ID, config key, env var, or free-text string across backend code, JS/TS, HTML and Go templates, `.env.example`, shell scripts, tests, and docs. The `[unclassified]` section can surface text that the parsers did not classify.

- Filter results with `--kind definition`, `--kind caller`, `--kind route`, or `--kind text`. Repeat the flag to combine sections, e.g. `codemap-lint --find '/api/users/[id]' --kind route --kind caller`. When every query is an API path and only `--kind route` is selected, the search skips caller and symbol analysis.
- For repeated scans of a project, pass `--parse-cache .cache/codemap-lint` to reuse Go and JS/TS tokens plus cached `LayerFacts` from unchanged files. Entries use a safe `(mtime_ns, size)` fast-path outside the racy-edit window (verifying SHA-256 for recently modified files) and are written atomically without per-file fsync overhead. The first run can take longer; edited files, config changes, and corrupt entries fall back cleanly. Each run still discovers current files and validates against the current config and parser code. The optional cache contains extracted source facts and tokens. Keep it local and remove its directory to reclaim space.
- Use `--exact` for whole-word matching and `-s` / `--case-sensitive` for short or uppercase identifiers (e.g. `PORT`).
- Search for the full name of a JavaScript or TypeScript function or service method to see the API requests extracted inside it. Use `--kind definition --kind caller` to focus on connections, then search for the API path to see matching routes.
- Use `--root <subdir>` to scope searches to a single subproject inside a monorepo.
- Use `--json` for structured output (empty sections are omitted automatically to save agent tokens).
- Route results explain how the query matched the route path. JSON reports `match` as `literal` for a direct path match, `normalized` when the normalized paths agree, `template` when a route parameter or catch-all covers the query, or `text` for a text match. These labels describe the path search; the HTTP method is shown separately.
- When an API path search includes both routes and callers, each local request can show the routes that match its HTTP method and path. JSON includes these results in `route_trace`. Multiple matches are shown as candidates. The result includes a handler name and definition line where the framework adapter can resolve them.
- If text output says `(no matches in scanned files)`, use `rg -n -F -- 'query' path/to/source` to search a specific directory or a file outside Codemap's scan.

For an endpoint's call graph, run `codemap-lint --trace /api/orders --direction both --depth 2`.
The upstream tree shows statically linked callers. The downstream tree follows named Go route handlers and
calls on statically known receiver types, including fields whose types come from an imported local package.
With `--json`, `chains` contains the downstream tree and `upstream_chains` contains the upstream tree for `both`.
Choose `--direction downstream` (the default), `upstream`, or `both` for a tree.
Use `--trace <start> --to <symbol>` for a single shortest path, without `--direction`.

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

### 3. `--check` — Cross-layer wiring linter (CI-ready)

Catches broken cross-layer contracts before they ship (exits `1` on errors):

Text output shows up to 40 items per informational category and reports how many were omitted. Use `--limit` to adjust the limit, `--all` for details, or `-q` for errors only. Error details, JSON output, and exit codes are independent of this limit.

For requests owned by another repo, declare exact signatures in `[external_api]`. The checker reports them as info after checking local routes. See the [configuration reference](docs/configuration.md#apis-owned-by-another-repository).

- **API coverage.** Counts distinct route paths, requests and URL references matched by path, and unresolved origins. If all counts are zero, text says `API coverage: no routes or requests detected` and JSON returns zero counts in `coverage`. A method mismatch still counts as a path match. Coverage does not affect the exit code, and `-q` hides the summary.
- **Unresolved requests.** Informational findings explain when a host or base URL could not be determined or when a wrapper argument was unavailable for route or method matching. JSON includes the explanation in `reason`.
- **Unmapped requests.** Finds URLs in fetch, Axios, HTMX, Thymeleaf, and JSP that have no matching route in a supported framework.
- **HTTP method mismatches:** `fetch('/api/orders', { method: 'DELETE' })` against a `GET`/`POST`-only route
- **Missing event handlers:** `onclick` / `onchange` / `oninput` / `onsubmit` calling undefined JS functions
- **Missing DOM IDs.** Checks JS ID lookups and HTMX `hx-target` values that use a single ID selector.
- **Env and config contracts.** Checks `.env.example` against environment reads in Python, JS/TS (including Hono bindings), Go, and Java/Kotlin. Spring `@Value` keys are checked against `application.properties` and flattened `application.yml` keys, including a gitignored `application*.yml`. `@ConfigurationProperties` fields count as readers of those keys. Absolute fetch URLs, including `localhost`, keep their origin in the finding. TanStack Start `createFileRoute` server handlers are routes.

  Spring config checks skip commented-out `@Value` reads and include discovered `.properties` files under `src/main/resources` referenced by literal `@PropertySource("classpath:...")` paths.
- **Proxy awareness (`proxied_fetches`).** Vite `server.proxy` and `preview.proxy` and Next.js `rewrites()` downgrade matching relative fetches to info findings when the proxy prefix has no local backend routes. Local backend routes still enforce `unmapped_fetches` and `method_mismatches`.
- **Multi-repo root hint (`nested_git_repos`).** Warns when run on a parent directory containing multiple git repositories without `.git`, `.codemap.toml`, or `pyproject.toml`, advising `--root <repo>`.
- **Scan coverage honesty (`scan_coverage` / `Coverage:`).** Text output ends with `Coverage: complete | partial (...) | unavailable (...)` and a deterministic `Next:` command hint (omitted with `-q`). In JSON, `--diff` and `--doctor` always include `scan_coverage`, while `--check`, `--sql`, `--find`, and `--trace` include `scan_coverage` whenever the scan is `partial` or `unavailable` (oversized files skipped, parse/adapter diagnostics, unresolved routes/origins/wrappers, or dynamic SQL).
- **Opt-in contracts (`.codemap.toml`):** multi-service cross-port checks, static AST settings validation + Levenshtein-1 typo detection, and canonical helper duplicate checks

```bash
codemap-lint --check
codemap-lint --check -q            # errors only (hide info findings)
codemap-lint --check --json
```

```text
method_mismatches:
  DELETE /api/orders (allowed: GET,POST) -> static/js/orders.js:42
missing_dom_ids:
  #order-total: static/js/orders.js:58
missing_onclick_handlers:
  exportCsv: templates/orders.html:19
```

### 4. `--check-docs` — Keep agent docs honest

Checks backticked names, file paths, API routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md` against the codebase. Text output lists a repeated finding once with all its document locations. Use `--json` for one record per occurrence.

Name matching includes word occurrences in Dart and Robot Framework source files. Route and DOM checks use the supported framework adapters.

```bash
codemap-lint --check-docs
```

### 5. `--sql [filter]` — Find SQL in source and migrations

Lists SQL statements in `.sql` files and SQL-shaped strings in Go, JavaScript, TypeScript, Python, Java, and Kotlin. The scan runs offline and reports file and line ranges, statement kind, and a `dynamic` hint for interpolation or concatenation. Source files without SQL signal keywords are pre-filtered before lexing or AST parsing, keeping scans fast on large polyglot repos. MySQL `START TRANSACTION` statements appear as `transaction`. Review dynamic snippets in source because the scan does not resolve runtime values or validate SQL.

```bash
codemap-lint --sql
codemap-lint --sql orders --limit 10
codemap-lint --root path/to/project --sql --all --json
```

The optional filter matches SQL text, file paths, kinds, or languages. Use `-s` for case-sensitive filtering, `--limit N` for a capped list, and `--all` for the full inventory. JSON follows the `codemap-rs --sql` inventory shape with `total`, `by_kind`, `by_lang`, and `items`, plus `truncated` when the output limit is reached. Counts describe all matches before the limit is applied.

Run `--sql`, `--find`, and `--check` in separate invocations. If combined, `--sql` takes precedence over `--find`, `--check`, and `--trace`.

### 6. `--diff [REF]` — Cross-layer blast radius for git changes

Maps git changes (working tree + untracked vs `HEAD`, or vs an explicit `REF` such as `HEAD~1` or `main`) onto routes, impacted API callers, outbound calls made in changed files, 2-hop upstream call-graph dependents (flagging hubs with `3+` external dependent files), SQL snippets in changed files, and scoped wiring errors.

```bash
codemap-lint --diff
codemap-lint --diff HEAD~1
codemap-lint --diff main --json
codemap-lint --diff --strict   # exits 1 when wiring_error_count > 0
```

`--diff` always reports `scan_coverage` in JSON (`complete`, `partial`, or `unavailable` for non-git repos / invalid refs) and ends text output with `Coverage:` and `Next:` lines.

---

## Quick Setup for AI Agents

Choose a starting point based on what the project contains.

| Project | How to follow the code |
| --- | --- |
| Backend only | Find the route, then search each handler or callee by name. In Java and Kotlin, keep the default output to see typed receiver calls under `[java_contexts]` where available. |
| UI only | Find the full name of a JS/TS handler or service method to see its definition, callers, and requests extracted from its body. Inspect the client configuration if the origin is unresolved. |
| Full stack | For a known endpoint, use `--trace <path> --direction both --depth 2` to locate client callers and server handlers. Use `--find <path>` when you need HTTP method and route match candidates. |
| SQL inventory | Use `--sql [filter] --limit 10` to locate statements, then read the source around dynamic fragments to see how they are assembled. |

```sh
codemap-lint --find loadOrders --exact --kind definition --kind caller --limit 8
codemap-lint --trace '/api/orders' --direction both --depth 2
codemap-lint --sql orders --limit 10
```

Open the relevant spans with `--outline` and read the source to confirm each connection. If a result is empty or a connection is missing, search the specific source directory with `rg -n -F`. Broaden a truncated result with `--all` only when you need the remaining locations.

Run `--check` after wiring edits and read the coverage summary before drawing conclusions. With zero route paths or zero checked requests, verify the relevant source or tests separately. Use `-q` for brief error output after checking scope, and `--check-docs` after renaming documented symbols, paths, or routes.

Copy the [agent template](docs/agent-templates.md) into your project's agent instructions.

---

## GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

---

## Zero Config by Default (Optional `.codemap.toml`)

`codemap-lint` auto-discovers your repository layout from the project root while respecting `.gitignore` (plus `.venv`, `node_modules`, `__pycache__`, `dist`, `build`, standard ecosystem caches like `.cache`/`.vite`/`.output`/`.astro`, vendored Go files, AI/Git worktree directories like `.worktrees` and `.<tool>/worktrees`, and generated minified/HTML bundles).

Need multi-service boundaries, static settings key validation, or CI baselines? Add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`. See [docs/configuration.md](docs/configuration.md).

---

## Documentation

- [Configuration Reference](docs/configuration.md)
- [AI Agent Templates (`AGENTS.md` / `CLAUDE.md` / `.cursorrules`)](docs/agent-templates.md)
- [Extending Language & Framework Adapters](docs/extending-languages.md)

---

## Supported Stacks

- **Python + Web:** FastAPI (`@app` / `APIRouter` / `include_router` / `add_api_route`), Flask (`Blueprint`), HTML/Jinja2, Vanilla JS, `.env.example`, `*.sh`
- **Next.js (TS/React).** App Router and Pages API routes under `pages/api` and `src/pages/api`, including index and dynamic paths. Direct `req.method` comparisons and switch cases supply verbs. Otherwise the method is `ANY`. Outlines include React handlers, wrapped callbacks and service methods. Axios clients imported through relative paths can use literal `baseURL` values in inline or local config objects.
- **Node.js.** Express routers, Fastify plugins, and Hono sub-apps with static mount prefixes. CodeMap follows Vite Connect middleware registered by dev and preview hooks. Literal mounts such as `middlewares.use('/api/jobs', handler)` appear as `ANY /api/jobs/*` and match requests at or under that prefix. Supported exact path guards can also provide HTTP methods. Vite `server.proxy` / `preview.proxy` prefixes can downgrade matching requests to info in frontend-only repos. Client extraction includes generic Axios calls and same-class fetch wrappers with a literal base path.
- **Go.** Gin and Echo route groups, Chi scoped routes and mounts to routers in the same package, Fiber route groups, and Go 1.22 method patterns in net/http. Environment reads include literal keys passed to same-package functions that forward a string parameter directly to `os.Getenv` or `os.LookupEnv`.
- **Vue.** Outline and find JavaScript or TypeScript symbols in inline script blocks. Wiring checks include API calls and DOM IDs.
- **HTMX.** Checks root-relative request URLs in HTML and Go templates. In templ components it follows static format strings passed to fmt.Sprintf and reports the component in the outline.
- **Java / Kotlin / Spring Boot & WebFlux:** `--outline` `.java` & `.kt` classes/methods/functions/annotations, `@RequestMapping` / `@GetMapping` / `@PostMapping`, Spring WebFlux (`RouterFunctions.route()`, Kotlin `router {}` DSL, and JVM `::method` references) ↔ Thymeleaf (`th:action` / `th:href`) / JSP / JS `fetch()`, `@Value("${...}")` ↔ `application.properties` / `application.yml`

For a Go and HTMX project, pass a Go source file to outline and search an endpoint to trace its callers.

```bash
codemap-lint --outline internal/orders/routes.go
codemap-lint --find /api/orders
codemap-lint --check
codemap-lint --check-docs
```

The project API prefixes control generic JavaScript URL extraction. Root-relative HTMX requests are checked across all path prefixes. See [the configuration reference](docs/configuration.md).

---

## Performance & Benchmarking

`codemap-lint` stays pure Python 3.11+ with zero external or native dependencies. It keeps scans fast using slotted dataclasses, memoized route normalization and matching, fast-path JS/TS/Go lexers, and SQL keyword pre-filtering.

Run the built-in synthetic benchmark (300 files, 1,500 routes and fetch calls):

```bash
PYTHONPATH=src python3 scripts/benchmark.py --runs 5 --json
```

Typical results are ~77–88 ms warm `--check` and ~116–126 ms cold `--check`.

---

## License

MIT License — see [LICENSE](LICENSE) for details.
