# codemap-lint

![Terminal demo showing codemap-lint finding a FastAPI route, flagging an HTMX method mismatch, and passing after the fix](https://raw.githubusercontent.com/wongsakornku/codemap-lint/main/docs/codemap-lint-demo.gif)

[![PyPI version](https://img.shields.io/pypi/v/codemap-lint)](https://pypi.org/project/codemap-lint/)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#quick-start)

**Catch broken frontend↔backend wiring before it ships.**

A zero-build, millisecond Rust verifier for polyglot REST, HTMX, templates, env vars, and `AGENTS.md` — built for CI pipelines and AI coding agent hooks.

## Quick Start

Run `codemap-lint` from your repo root with zero config, no project build, and no precomputed index:

```bash
# Homebrew (macOS / Linux — also installs short command: cmlint)
brew install wongsakornku/tap/codemap-lint

# Python / uv (published on PyPI — zero Python runtime dependencies)
uvx codemap-lint --check

# Also available via pip / pipx
python -m pip install codemap-lint
# or: pipx install codemap-lint
```

Ecosystem-native distribution channels (`npx`, `cargo binstall`, standalone release binaries, and the official GitHub Action) are tracked in the release pipeline and docs. `codemap-lint` itself is a single native Rust binary with zero runtime dependencies and includes a built-in stdio MCP server (`codemap-lint mcp`). See [Installation Notes](docs/cli-reference.md#installation-notes) for local builds from source.

## Did my change break any wiring?

### 1. Catch 404s and HTTP method mismatches (`--check`)

FastAPI registers `POST /api/orders`. The button in *templates/orders.html* sends `GET`.

```html
<button hx-get="/api/orders">Create order</button>
```

`codemap-lint --check -q` reports the call site below and exits with status 1.

```text
FAIL (1 issue, 22ms)
[HTML->API] templates/orders.html:1 GET /api/orders (allowed: POST)
```

Change the button to `hx-post` and rerun the check. The example now exits with status 0.

```text
OK (2 files, 0 issues, 21ms)
```

<details>
<summary>Reproduce the example</summary>

In an empty directory, save the HTML above as *templates/orders.html* and the Python below as *app.py*. Run the check from that directory. The linter reads both files directly, so you can try this without installing FastAPI or starting a server.

```python
from fastapi import FastAPI

app = FastAPI()


@app.post("/api/orders")
def create_order():
    return {"ok": True}
```

</details>

### 2. Gate Pull Requests on cross-layer drift (`--diff --strict`)

Start with the working FastAPI + HTMX example above. In the next commit, change the route from `POST` to `GET` while the button still sends `POST`.

```bash
codemap-lint --diff HEAD~1 --strict
```

The diff report shows the changed route and the affected template, even though only the Python file changed.

```text
[changed_files]
  M app.py
[routes_in_changed]
  GET /api/orders -> app.py:6 (create_order)
[wiring_errors]
  method_mismatch: POST /api/orders (allowed: GET) -> templates/orders.html:1
Coverage: complete
```

`--strict` exits with status 1 for this wiring error. In CI, pass the PR base ref to check the PR's changes.

### 3. Catch stale `AGENTS.md` / `CLAUDE.md` references (`--check-docs`)

Verify that file paths, symbols, routes, and DOM IDs cited in your agent instructions and documentation still exist in the codebase.

```bash
codemap-lint --check-docs
```

## AI Coding Agent Hooks & CI

### AI Agent Post-Edit Hook

Prefer a deterministic CLI hook (zero MCP schema overhead) over heavy MCP tool lists. Copy this snippet into `AGENTS.md` or `CLAUDE.md`:

```markdown
After editing API routes, configuration, frontend requests, or UI hooks, run `codemap-lint --diff HEAD --check -q`.
If scan coverage is partial or no routes were detected, verify the affected wiring in source or tests.
```

See [AI Agent Templates](docs/agent-templates.md) for navigation and documentation check snippets.

### GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

## Code Navigation (`--find`, `--trace`, `--outline`)

When you need to locate a route definition or follow a cross-layer call chain without booting the app:

```bash
codemap-lint --find /api/orders --kind route
```

```text
[routes]
  POST /api/orders -> app.py:6 (create_order) [match: literal]
```

Follow a backend-only Go endpoint from route registration through handler, service, and store:

```bash
codemap-lint --trace /api/orders --depth 3
```

![Terminal demo running codemap-lint trace and showing the route, handler, service, and store with file and line numbers](https://raw.githubusercontent.com/wongsakornku/codemap-lint/main/docs/codemap-lint-backend-demo.gif)

```text
  GET /api/orders -> main.go:7
    listOrders via handles -> handlers.go:7
      OrderService.List via calls -> service.go:7
        OrderStore.FindAll via calls -> store.go:5
```

## When to use it

`codemap-lint` shines in **server-rendered, hypermedia, and polyglot REST** repos where string-based wiring slips past compilers and LSPs — FastAPI/Django/Flask + HTMX/Jinja2/JS, Go + templ/HTMX, Spring Boot + Thymeleaf, and Node/Next.js/Rust services without end-to-end codegen.

If your project is a pure TypeScript monorepo with end-to-end tRPC, GraphQL, or OpenAPI codegen, your type system already covers most API request/route checks. `codemap-lint` is not a replacement for compile-time schemas, though it can still catch drift outside that contract (raw `fetch` calls, webhooks, env/config reads, and stale agent instructions).

## Supported Ecosystems & Secondary Capabilities

- **Python:** FastAPI, Flask, Django, Django Ninja, HTML/Jinja2, Vanilla JS, and Python 3.12+ AST syntax (`type` aliases, `match`, `except*`)
- **Go:** Gin, Echo, Chi, Fiber, Gorilla Mux (subrouters, multiline closures, fluent builders), Huma, Go 1.22+ `net/http`, `templ`/HTML templates
- **Java / Kotlin:** Spring Boot, Spring WebFlux, Spring HTTP interfaces (`@HttpExchange` / `@GetExchange`), Thymeleaf, JSP, `@Value` / `@ConfigurationProperties`, Java records/text blocks, and Kotlin raw strings
- **Node.js & Frontend:** Express, Fastify, Hono, Koa, Elysia, Vite middleware/proxy, TanStack Start, SvelteKit, tRPC, Next.js App & Pages APIs, Vue inline `<script>`, and `oxc_parser`-backed JS/TS outlines, env reads, and adapter detection
- **Rust:** Axum, Actix-web, and Rocket routes, outlines, symbol search, call-graph traces, env var reads, and inline SQL
- **HTMX / HTML / CSS:** Root-relative request checks in HTML, Go templates, and `templ`; `#id` indexing/outlines; inline `<script>` call-graph traces
- **Config & Env:** `.env.example`, `application.properties`, `application.yml`, non-minified `.json`, `*.sh`
- **Secondary capabilities:** SQL statement inventory (`--sql`), Robot Framework test/keyword outlines & RequestsLibrary route links, MCP tool/resource extraction, declarative custom `route_rules` in `.codemap.toml`, manifest compatibility checks (`--doctor`), and built-in stdio MCP server (`codemap-lint mcp`)

See [Supported Stacks](docs/supported-stacks.md) for framework-specific behavior and examples.

## Key Commands

| Command | Use it to |
| --- | --- |
| `--check` | Verify frontend↔backend routes, HTTP methods, DOM IDs, handlers, and env/config reads. |
| `--diff HEAD~1 --strict` | Map git changes to affected routes and callers, and fail on scoped wiring errors. |
| `--check-docs` | Find stale references in `AGENTS.md`, `CLAUDE.md`, and project docs. |
| `--find /api/orders` | Find route definitions and references across layers (optional repeatable `--path <dir>` scoping). |
| `--trace /api/orders --direction both` | Follow static connections around an endpoint. |
| `--outline <path>` | See structural signatures and cross-layer hooks before opening a file or directory. |
| `--sql orders` | Inventory matching SQL in migrations and source strings. |
| `mcp` | Run the built-in stdio MCP server exposing analysis tools over JSON-RPC. |

Add `--full` to `--outline` for line ranges or to `--check` for coverage and informational findings. See the [CLI Reference](docs/cli-reference.md) for flags, JSON output, coverage, and benchmarks.

## Configuration

`codemap-lint` works with zero config by auto-discovering your repo layout while respecting `.gitignore` (plus standard caches, `vendor/`, build outputs, worktrees, and minified bundles). For multi-service boundaries, `[external_api]`, HTTP wrappers, custom `route_rules`, or CI baselines, add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`—see [Configuration Reference](docs/configuration.md).

## Documentation

- [CLI Reference](docs/cli-reference.md) — Flags, JSON output, `--parse-cache`, installation notes, and benchmarks
- [Supported Stacks](docs/supported-stacks.md) — Framework-specific extraction and wiring rules
- [Configuration Reference](docs/configuration.md) — `.codemap.toml`, `[external_api]`, wrappers, and baselines
- [AI Agent Templates](docs/agent-templates.md) — Snippets for `AGENTS.md` / `CLAUDE.md` / `.cursorrules`
- [MCP Server Guide](docs/mcp.md) — Lean 5-tool and full 9-tool stdio MCP server setup for Claude Code, Cursor, Codex, and Antigravity
- [CI & Stack Integrations](docs/integrations.md) — GitHub Actions (SARIF & PR summary) and starter templates for FastAPI/Django+HTMX, Go+templ+HTMX, and Spring Boot+Thymeleaf
- [Benchmarks & OSS Audit](docs/benchmarks.md) — Reproducible latency, RSS, MCP schema footprint, catch-rate fixtures, and OSS audit scripts
- [Extending Language & Framework Adapters](docs/extending-languages.md)

## License

MIT License — see [LICENSE](LICENSE) for details.
