# codemap

[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-blue)](https://www.python.org/downloads/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#why-codemap)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)

**Zero-Dependency Cross-Layer Code Map & Wiring Linter for AI Coding Agents**

Pure Python 3.11+ standard library (uses built-in `tomllib` — no `tomli` or third-party packages). Zero database, zero cache — runs live in ~70–160 ms directly on your repository across **Python (FastAPI / Flask)**, **Node.js (Express / Fastify / Hono / Vite)**, **Next.js (TS/React)**, **Vue**, **Go (Gin / Echo / Chi / Fiber / net/http)**, **Java / Kotlin (Spring Boot & WebFlux)**, and **HTML templates with HTMX**.

---

## Why `codemap`?

Traditional Repo Maps and Knowledge Graphs (Aider Repo Map, Tree-sitter call graphs, LSP, embedding indexes) excel at AST symbol graphs within one language, **but miss the string-literal bridges that hold web apps together**:

| Capability | Repo Map / Tree-sitter / Graph | `codemap` |
|---|---|---|
| **Cross-layer string bridges** (`fetch` / Axios / HTMX / Thymeleaf ↔ FastAPI, Flask, Express/Fastify/Hono, Next.js App Router, Go, Spring Boot & WebFlux) | Misses string-literal URLs & template concatenations | First-class polyglot route ↔ request & HTTP method verification |
| **Templates, DOM & Proxy wiring** (HTML / Vue / HTMX `onclick`, `#id`, `hx-target` + Vite `server.proxy`) | Separate parsers, unlinked | Flags broken handlers & missing DOM IDs; safely downgrades frontend-only proxied calls without masking local backend routes |
| **Env & Config contracts** (`process.env` / `os.Getenv` / `@Value` ↔ `.env.example`, `application.properties` / `application.yml`) | Text search only | Flags undeclared env reads, unused examples, and missing config keys in the same live scan |
| **Cache / DB / Index warm-up** | Requires cache or graph rebuilds that go stale mid-edit | **Zero cache** — always reflects live files on disk |
| **Dependencies** | Tree-sitter grammars, embeddings, or Node/JVM runtimes | **Pure Python 3.11+ stdlib** (`uvx` / `pip` in <1s) |
| **Wiring & Docs Linter** | Navigation only | `--check` & `--check-docs` fail CI on broken links or stale agent docs |

---

## Installation

```bash
# Run directly without installing (PyPI package: codemap-lint)
uvx codemap-lint --check

# Or install into your environment (provides the `codemap` CLI)
pip install codemap-lint
codemap --check

# Try directly from GitHub before PyPI release
uvx --from git+https://github.com/wongsakornku/codemap-lint codemap --check
```

> **Agent Sandbox tip:** When an AI coding agent runs inside a restricted sandbox where directories outside the active workspace aren't mounted, install non-editably (`pip install /path/to/codemap-lint` or `pip install git+https://github.com/wongsakornku/codemap-lint.git`) instead of `pip install -e ...` so `codemap` works immediately inside any project environment.
>
> **Standalone `zipapp` for Node.js, Go, and Java projects**
> ```bash
> git clone https://github.com/wongsakornku/codemap-lint.git
> mkdir -p ~/.local/bin
> python3 -m zipapp codemap-lint/src -p "/usr/bin/env python3" -m "code_map.cli:run" -c -o ~/.local/bin/codemap
> chmod +x ~/.local/bin/codemap
> ```

---

## Core Modes

### 1. `--outline <file>` — Save tokens before reading large files

Returns symbols and exact line ranges for Python (FastAPI/Flask route badges + constants), Next.js TS/React (`component`, `hook`, `fn`, `interface`, `type`, `route.ts` verb badges), Vue (`.vue` `<script>` blocks), Java/Kotlin/Spring Boot (`class`, `interface`, `object`, `method`, `fn`, `@RestController`, `@RequestMapping`/`@GetMapping` badges), Go (types, structs, interfaces, functions, and receiver methods), HTML and templates (script blocks, template references, and landmark IDs), and JavaScript.

```bash
codemap --outline app/routes.py
```

```text
# app/routes.py (142 lines)
12-18   fn      get_orders      GET /api/orders
20-34   fn      create_order    POST /api/orders
36-88   class   OrderService
40-62   method  OrderService.validate
```

### 2. `--find <query>` — Cross-layer trace in one command

Traces a symbol, API route, DOM ID, config key, env var, or free-text string across backend code, JS/TS, HTML and Go templates, `.env.example`, shell scripts, tests, and docs — with `[unclassified]` fallback for 100% recall.

- Use `--exact` for whole-word matching and `-s` / `--case-sensitive` for short or uppercase identifiers (e.g. `PORT`).
- Use `--root <subdir>` to scope searches to a single subproject inside a monorepo.
- Use `--json` for structured output (empty sections are omitted automatically to save agent tokens).

```bash
codemap --find /api/orders
codemap --find on_message --exact
codemap --find PORT --exact -s
codemap --find create_order,OrderService --all
codemap --root services/orders --find OrderService --json
```

```text
# find: /api/orders
[routes]
  GET /api/orders -> app/routes.py:12
  POST /api/orders -> app/routes.py:20
[fetches]
  /api/orders -> static/js/orders.js:18 (in loadOrders)
  /api/orders -> static/js/orders.js:42 (in deleteOrder)
[tests]
  tests/test_orders.py:14 (3 hits)
```

### 3. `--check` — Cross-layer wiring linter (CI-ready)

Catches broken cross-layer contracts before they ship (exits `1` on errors):

- **Unmapped requests.** Finds URLs in fetch, Axios, HTMX, Thymeleaf, and JSP that have no matching route in a supported framework.
- **HTTP method mismatches:** `fetch('/api/orders', { method: 'DELETE' })` against a `GET`/`POST`-only route
- **Missing event handlers:** `onclick` / `onchange` / `oninput` / `onsubmit` calling undefined JS functions
- **Missing DOM IDs.** Checks JS ID lookups and HTMX `hx-target` values that use a single ID selector.
- **Env and config contracts.** Checks `.env.example` against environment reads in Python, JS/TS (including Hono bindings), Go, and Java/Kotlin. Spring configuration references are checked against `application.properties` or `application.yml`.
- **Vite proxy awareness (`proxied_fetches`).** Frontend-only Vite repos using `server.proxy` or `preview.proxy` downgrade matching relative fetches to info findings, while fullstack repos with local backend routes under that prefix still enforce `unmapped_fetches` and `method_mismatches`.
- **Multi-repo root hint (`nested_git_repos`).** Warns when run on a parent directory containing multiple git repositories without `.git`, `.codemap.toml`, or `pyproject.toml`, advising `--root <repo>`.
- **Opt-in contracts (`.codemap.toml`):** multi-service cross-port checks, static AST settings validation + Levenshtein-1 typo detection, and canonical helper duplicate checks

```bash
codemap --check
codemap --check -q            # errors only (hide info findings)
codemap --check --json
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

Verifies that backticked symbol names, file paths, API routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md` actually exist in the codebase.

```bash
codemap --check-docs
```

---

## Quick Setup for AI Agents

Paste this short rule block into your `CLAUDE.md`, `AGENTS.md`, or `.cursorrules`:

```markdown
## Code Navigation (`codemap`)
- Large files (>150 lines): run `codemap --outline <file>` first, then read only needed lines.
- Trace symbols, routes, DOM `#id`s, or env vars: `codemap --find <query>`.
- Run `codemap --check` after editing routes, fetch or Axios calls, HTMX attributes, event handlers, or DOM IDs.
- After renaming or removing files or symbols: `codemap --check-docs`.
```

See [docs/agent-templates.md](docs/agent-templates.md) for the full template.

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

`codemap` auto-discovers your repository layout from the project root while respecting `.gitignore` (plus `.venv`, `node_modules`, `__pycache__`, `dist`, `build`, standard ecosystem caches like `.cache`/`.vite`/`.output`/`.astro`, vendored Go files, AI/Git worktree directories like `.worktrees` and `.<tool>/worktrees`, and generated minified/HTML bundles).

Need multi-service boundaries, static settings key validation, or CI baselines? Add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`. See [docs/configuration.md](docs/configuration.md).

---

## Documentation

- [Configuration Reference](docs/configuration.md)
- [AI Agent Templates (`AGENTS.md` / `CLAUDE.md` / `.cursorrules`)](docs/agent-templates.md)
- [Extending Language & Framework Adapters](docs/extending-languages.md)

---

## Supported Stacks

- **Python + Web:** FastAPI (`@app` / `APIRouter` / `include_router` / `add_api_route`), Flask (`Blueprint`), HTML/Jinja2, Vanilla JS, `.env.example`, `*.sh`
- **Next.js (TS/React):** App Router `app/api/**/route.{ts,tsx,js}` ↔ `fetch('/api/...')`, `--outline` for `.tsx`/`.ts` (`component`, `hook`, `fn`, `interface`, `type`), `process.env.*` ↔ `.env.example`
- **Node.js.** Express routers, Fastify plugins, and Hono sub-apps with static mount prefixes. CodeMap traces Vite Connect middleware registered by dev and preview hooks when the mount, path guard, and HTTP methods are visible in source, and recognizes Vite `server.proxy` / `preview.proxy` prefixes for safe info-downgrade on frontend-only repos. Client extraction includes generic Axios calls and same-class fetch wrappers with a literal base path.
- **Go.** Gin and Echo route groups, Chi scoped routes and mounts to routers in the same package, Fiber route groups, and Go 1.22 method patterns in net/http. Outline and find cover Go symbols, test files, and environment reads.
- **Vue.** Outline and find JavaScript or TypeScript symbols in inline script blocks. Wiring checks include API calls and DOM IDs.
- **HTMX.** Checks root-relative request URLs in HTML and Go templates. In templ components it follows static format strings passed to fmt.Sprintf and reports the component in the outline.
- **Java / Kotlin / Spring Boot & WebFlux:** `--outline` `.java` & `.kt` classes/methods/functions/annotations, `@RequestMapping` / `@GetMapping` / `@PostMapping`, Spring WebFlux (`RouterFunctions.route()`, Kotlin `router {}` DSL, and JVM `::method` references) ↔ Thymeleaf (`th:action` / `th:href`) / JSP / JS `fetch()`, `@Value("${...}")` ↔ `application.properties` / `application.yml`

For a Go and HTMX project, pass a Go source file to outline and search an endpoint to trace its callers.

```bash
codemap --outline internal/orders/routes.go
codemap --find /api/orders
codemap --check
codemap --check-docs
```

The project API prefixes control generic JavaScript URL extraction. Root-relative HTMX requests are checked across all path prefixes. See [the configuration reference](docs/configuration.md).

---

## License

MIT License — see [LICENSE](LICENSE) for details.
